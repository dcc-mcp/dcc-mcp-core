//! True multi-process concurrent seqlock and orphan-GC stress tests for
//! `dcc_mcp_shm::SharedBuffer`.

use std::env;
use std::process::Command;
use std::time::{Duration, Instant};

use dcc_mcp_shm::SharedBuffer;

const ROLE_ENV: &str = "DCC_MCP_SHM_ROLE";
const NAME_ENV: &str = "DCC_MCP_SHM_NAME";
const ID_ENV: &str = "DCC_MCP_SHM_ID";
const WRITER_ID_ENV: &str = "DCC_MCP_SHM_WRITER_ID";
const ITERS_ENV: &str = "DCC_MCP_SHM_ITERS";
const DONE_SENTINEL: &[u8] = b"__DCC_SHM_DONE__";

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Frame layout:
/// `[writer_id: u32 LE][gen: u64 LE][payload_len: u32 LE][pattern bytes...][fnv1a64: u64 LE]`
fn encode_frame(writer_id: u32, gen_num: u64, payload_len: usize) -> Vec<u8> {
    let mut frame = Vec::with_capacity(16 + payload_len + 8);
    frame.extend_from_slice(&writer_id.to_le_bytes());
    frame.extend_from_slice(&gen_num.to_le_bytes());
    frame.extend_from_slice(&(payload_len as u32).to_le_bytes());
    let pat = ((gen_num.wrapping_mul(31) ^ u64::from(writer_id)) & 0xFF) as u8;
    for i in 0..payload_len {
        frame.push(pat.wrapping_add((i & 0x1F) as u8));
    }
    let checksum = fnv1a64(&frame);
    frame.extend_from_slice(&checksum.to_le_bytes());
    frame
}

fn verify_frame(frame: &[u8]) -> Result<(u32, u64), String> {
    if frame.len() < 24 {
        return Err(format!("frame too short: {} bytes", frame.len()));
    }
    let writer_id = u32::from_le_bytes(frame[0..4].try_into().unwrap());
    let gen_num = u64::from_le_bytes(frame[4..12].try_into().unwrap());
    let payload_len = u32::from_le_bytes(frame[12..16].try_into().unwrap()) as usize;
    let expected_total = 16 + payload_len + 8;
    if frame.len() != expected_total {
        return Err(format!(
            "torn length: got {} bytes, header says {}",
            frame.len(),
            expected_total
        ));
    }
    let expected_checksum = fnv1a64(&frame[..16 + payload_len]);
    let actual_checksum =
        u64::from_le_bytes(frame[16 + payload_len..expected_total].try_into().unwrap());
    if actual_checksum != expected_checksum {
        return Err(format!(
            "torn checksum for writer={writer_id} gen={gen_num} len={payload_len}: expected {expected_checksum:#x}, got {actual_checksum:#x}"
        ));
    }
    let pat = ((gen_num.wrapping_mul(31) ^ u64::from(writer_id)) & 0xFF) as u8;
    for (i, &b) in frame[16..16 + payload_len].iter().enumerate() {
        let expected_b = pat.wrapping_add((i & 0x1F) as u8);
        if b != expected_b {
            return Err(format!(
                "torn byte at offset {i}: expected {expected_b:#x}, got {b:#x}"
            ));
        }
    }
    Ok((writer_id, gen_num))
}

/// Child-process entry point invoked via `--exact child_runner --nocapture`.
#[test]
fn child_runner() {
    let Ok(role) = env::var(ROLE_ENV) else {
        return;
    };
    let name = env::var(NAME_ENV).expect("NAME_ENV");
    let id = env::var(ID_ENV).expect("ID_ENV");

    match role.as_str() {
        "writer" => {
            let iters: u64 = env::var(ITERS_ENV).unwrap().parse().unwrap();
            let writer_id: u32 = env::var(WRITER_ID_ENV)
                .unwrap_or_else(|_| "1".into())
                .parse()
                .unwrap();
            let send_done = env::var("DCC_MCP_SHM_SEND_DONE").as_deref() == Ok("1");
            let buf = SharedBuffer::open(&name, &id).expect("writer open");
            let sizes = [17usize, 512, 4096, 32768, 65500];
            for g in 1..=iters {
                let sz = sizes[(g as usize) % sizes.len()];
                let frame = encode_frame(writer_id, g, sz);
                buf.write(&frame).expect("writer write");
            }
            if send_done {
                buf.write(DONE_SENTINEL).expect("writer done");
            }
        }
        "reader" => {
            let check_monotonic = env::var("DCC_MCP_SHM_MONOTONIC").as_deref() == Ok("1");
            let min_reads: usize = env::var("DCC_MCP_SHM_MIN_READS")
                .unwrap_or_else(|_| "1".into())
                .parse()
                .unwrap();
            let buf = SharedBuffer::open(&name, &id).expect("reader open");
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut last_gen = 0u64;
            let mut verified = 0usize;
            while Instant::now() < deadline {
                let data = buf.read().expect("reader read");
                if data == DONE_SENTINEL {
                    break;
                }
                if data.is_empty() {
                    std::thread::yield_now();
                    continue;
                }
                let (_wid, gen_num) = verify_frame(&data).expect("frame verification");
                if check_monotonic {
                    assert!(
                        gen_num >= last_gen,
                        "non-monotonic generation: {gen_num} < {last_gen}"
                    );
                    last_gen = gen_num;
                }
                verified += 1;
            }
            assert!(
                verified >= min_reads,
                "reader verified only {verified} frames (expected >= {min_reads})"
            );
        }
        #[cfg(unix)]
        "hold_live" => {
            use std::io::Read;
            let ttl_buf = SharedBuffer::create_with_ttl(&id, 1024, None).expect("child create");
            ttl_buf.write(b"alive").expect("child write");
            println!("READY:{}:{}", ttl_buf.name(), ttl_buf.id);
            let mut sink = [0u8; 1];
            let _ = std::io::stdin().read(&mut sink);
        }
        other => panic!("unknown child role: {other}"),
    }
}

#[test]
fn test_multiprocess_single_writer_three_readers_zero_torn_reads() {
    let buf = SharedBuffer::create(64 * 1024).unwrap();
    let initial = encode_frame(1, 0, 17);
    buf.write(&initial).unwrap();

    let exe = env::current_exe().unwrap();
    let name = buf.name();

    let mut readers = Vec::new();
    for _ in 0..3 {
        let child = Command::new(&exe)
            .args(["--exact", "child_runner", "--nocapture"])
            .env(ROLE_ENV, "reader")
            .env(NAME_ENV, &name)
            .env(ID_ENV, &buf.id)
            .env("DCC_MCP_SHM_MONOTONIC", "1")
            .env("DCC_MCP_SHM_MIN_READS", "10")
            .spawn()
            .expect("spawn reader");
        readers.push(child);
    }

    let writer = Command::new(&exe)
        .args(["--exact", "child_runner", "--nocapture"])
        .env(ROLE_ENV, "writer")
        .env(NAME_ENV, &name)
        .env(ID_ENV, &buf.id)
        .env(WRITER_ID_ENV, "1")
        .env(ITERS_ENV, "1500")
        .env("DCC_MCP_SHM_SEND_DONE", "1")
        .spawn()
        .expect("spawn writer");

    let w_out = writer.wait_with_output().unwrap();
    assert!(
        w_out.status.success(),
        "writer failed: {}",
        String::from_utf8_lossy(&w_out.stderr)
    );

    for (idx, r) in readers.into_iter().enumerate() {
        let out = r.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "reader {idx} failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn test_multiprocess_two_writers_two_readers_contention() {
    let buf = SharedBuffer::create(64 * 1024).unwrap();
    let initial = encode_frame(1, 0, 32);
    buf.write(&initial).unwrap();

    let exe = env::current_exe().unwrap();
    let name = buf.name();

    let mut readers = Vec::new();
    for _ in 0..2 {
        let child = Command::new(&exe)
            .args(["--exact", "child_runner", "--nocapture"])
            .env(ROLE_ENV, "reader")
            .env(NAME_ENV, &name)
            .env(ID_ENV, &buf.id)
            .env("DCC_MCP_SHM_MONOTONIC", "0")
            .env("DCC_MCP_SHM_MIN_READS", "10")
            .spawn()
            .expect("spawn reader");
        readers.push(child);
    }

    let mut writers = Vec::new();
    for wid in 1u32..=2 {
        let child = Command::new(&exe)
            .args(["--exact", "child_runner", "--nocapture"])
            .env(ROLE_ENV, "writer")
            .env(NAME_ENV, &name)
            .env(ID_ENV, &buf.id)
            .env(WRITER_ID_ENV, wid.to_string())
            .env(ITERS_ENV, "500")
            .env("DCC_MCP_SHM_SEND_DONE", "0")
            .spawn()
            .expect("spawn writer");
        writers.push(child);
    }

    for (idx, w) in writers.into_iter().enumerate() {
        let out = w.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "writer {idx} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Signal both readers to exit once writers finish.
    buf.write(DONE_SENTINEL).unwrap();

    for (idx, r) in readers.into_iter().enumerate() {
        let out = r.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "reader {idx} failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[cfg(unix)]
#[test]
fn test_gc_orphans_respects_live_process_and_cleans_killed_child() {
    use dcc_mcp_shm::gc_orphans;
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;

    let id = format!("gctest{}", std::process::id());
    let exe = env::current_exe().unwrap();
    let mut child = Command::new(&exe)
        .args(["--exact", "child_runner", "--nocapture"])
        .env(ROLE_ENV, "hold_live")
        .env(NAME_ENV, format!("ds_{id}"))
        .env(ID_ENV, &id)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn hold_live child");

    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).unwrap();
        assert!(n > 0, "child exited before READY");
        if line.starts_with("READY:") {
            break;
        }
    }
    let parts: Vec<&str> = line.trim().split(':').collect();
    let seg_name = parts[1].to_string();
    let seg_id = parts[2].to_string();

    // While child is alive, gc_orphans(ZERO) must NOT unlink its segment.
    let _ = gc_orphans(Duration::ZERO);
    let reopened = SharedBuffer::open(&seg_name, &seg_id).expect("live segment must survive GC");
    assert_eq!(reopened.read().unwrap(), b"alive");
    drop(reopened);

    // Kill child abruptly (SIGKILL) so its Drop does not run, then wait.
    child.kill().unwrap();
    let _ = child.wait().unwrap();

    // Now sentinel lock and owner PID are dead — gc_orphans(ZERO) must unlink it.
    let removed = gc_orphans(Duration::ZERO);
    assert!(removed >= 1, "expected >= 1 orphan removed, got {removed}");
    assert!(SharedBuffer::open(&seg_name, &seg_id).is_err());
}
