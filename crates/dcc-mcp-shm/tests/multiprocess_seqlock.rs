//! True multi-process concurrent seqlock and orphan-GC stress tests for
//! `dcc_mcp_shm::SharedBuffer`.
//!
//! Writers signal readiness with a dedicated file (never the overwritable
//! shared payload) before emitting numbered frames starting at generation 1,
//! then a DONE frame when finished. Readers require verified numbered frames
//! from every expected writer, so neither the parent's seed frame nor a READY
//! frame can satisfy the frame-count assertions.

use std::env;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use dcc_mcp_shm::SharedBuffer;

const ROLE_ENV: &str = "DCC_MCP_SHM_ROLE";
const NAME_ENV: &str = "DCC_MCP_SHM_NAME";
const ID_ENV: &str = "DCC_MCP_SHM_ID";
const WRITER_ID_ENV: &str = "DCC_MCP_SHM_WRITER_ID";
const ITERS_ENV: &str = "DCC_MCP_SHM_ITERS";
const READY_DIR_ENV: &str = "DCC_MCP_SHM_READY_DIR";
const ACK_DIR_ENV: &str = "DCC_MCP_SHM_ACK_DIR";
const READER_ID_ENV: &str = "DCC_MCP_SHM_READER_ID";
const DONE_SENTINEL: &[u8] = b"__DCC_SHM_DONE__";
const TEST_TIMEOUT: Duration = Duration::from_secs(60);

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

/// Owns every spawned child and kills/reaps any that are still running when
/// it drops — including on an early `panic!` from a wait or an assertion.
/// This guarantees no orphaned writer/reader survives a failed test.
struct ChildGuard {
    children: Vec<(String, Child)>,
}

impl ChildGuard {
    fn new() -> Self {
        Self {
            children: Vec::new(),
        }
    }

    fn spawn(&mut self, label: impl Into<String>, mut cmd: Command) -> &mut Child {
        let label = label.into();
        let child = cmd.spawn().unwrap_or_else(|e| panic!("spawn {label}: {e}"));
        self.children.push((label, child));
        &mut self.children.last_mut().unwrap().1
    }

    /// Bounded wait for one child; a timeout kills just that child (the guard
    /// still cleans up the rest on drop if this call panics).
    fn wait_bounded(&mut self, label: &str, deadline: Instant) -> std::process::Output {
        loop {
            let idx = self
                .children
                .iter()
                .position(|(name, _)| name == label)
                .unwrap_or_else(|| panic!("child {label} not tracked"));
            let status = self.children[idx].1.try_wait().expect("try_wait");
            if let Some(status) = status {
                let (_, child) = self.children.remove(idx);
                return child
                    .wait_with_output()
                    .unwrap_or_else(|_| std::process::Output {
                        status,
                        stdout: Vec::new(),
                        stderr: Vec::new(),
                    });
            }
            if Instant::now() >= deadline {
                let (_, mut child) = self.children.remove(idx);
                let _ = child.kill();
                let status = child.wait().expect("wait after kill");
                panic!("{label} exceeded the test deadline and was killed ({status})");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        for (label, child) in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
            eprintln!("cleanup: killed/reaped child {label}");
        }
    }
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
            // Signal readiness with a dedicated file that the shared payload
            // cannot overwrite: the parent polls for this marker before it
            // starts waiting for frames.
            if let Ok(dir) = env::var(READY_DIR_ENV) {
                let marker = std::path::Path::new(&dir).join(format!("writer-{writer_id}.ready"));
                std::fs::write(&marker, b"1").expect("write ready marker");
            }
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
            let expected_writers: Vec<u32> = env::var("DCC_MCP_SHM_EXPECTED_WRITERS")
                .unwrap_or_else(|_| "1".into())
                .split(',')
                .filter_map(|s| s.parse().ok())
                .collect();
            let buf = SharedBuffer::open(&name, &id).expect("reader open");
            let ack_dir = env::var(ACK_DIR_ENV).ok();
            let reader_id = env::var(READER_ID_ENV).unwrap_or_else(|_| "0".into());
            let deadline = Instant::now() + TEST_TIMEOUT;
            let mut last_gen = 0u64;
            let mut verified = 0usize;
            let mut seen_writers = std::collections::HashSet::new();
            let mut seen_frames: std::collections::HashSet<(u32, u64)> =
                std::collections::HashSet::new();
            let write_ack = || {
                if let Some(dir) = &ack_dir {
                    let marker = std::path::Path::new(dir).join(format!("reader-{reader_id}.ack"));
                    std::fs::write(marker, b"1").expect("write reader ack marker");
                }
            };
            while Instant::now() < deadline {
                let data = buf.read().expect("reader read");
                let satisfied = verified >= min_reads
                    && expected_writers.iter().all(|w| seen_writers.contains(w));
                if data == DONE_SENTINEL {
                    // NEVER treat DONE as proof that frames were observed: a
                    // late-started reader could otherwise fail after the
                    // writer overwrote every frame. Only exit once we have
                    // actually verified the required frames, and acknowledge
                    // that fact to the parent before leaving.
                    if satisfied {
                        write_ack();
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                }
                if data.is_empty() {
                    std::thread::yield_now();
                    continue;
                }
                let (writer_id, gen_num) = verify_frame(&data).expect("frame verification");
                if check_monotonic {
                    assert!(
                        gen_num >= last_gen,
                        "non-monotonic generation: {gen_num} < {last_gen}"
                    );
                    last_gen = gen_num;
                }
                // Generation 0 is the parent's seed/READY frame; only numbered
                // frames from child writers count toward the assertions.
                if gen_num == 0 {
                    continue;
                }
                // De-duplicate: re-reading a stable frame must not inflate the
                // count and let the reader pass without observing new writes.
                if !seen_frames.insert((writer_id, gen_num)) {
                    continue;
                }
                seen_writers.insert(writer_id);
                verified += 1;
                if verified >= min_reads
                    && expected_writers.iter().all(|w| seen_writers.contains(w))
                {
                    write_ack();
                    break;
                }
            }
            assert!(
                verified >= min_reads,
                "reader verified only {verified} frames (expected >= {min_reads})"
            );
            for writer in &expected_writers {
                assert!(
                    seen_writers.contains(writer),
                    "reader never observed a frame from writer {writer}"
                );
            }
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

struct ReaderCfg<'a> {
    name: &'a str,
    id: &'a str,
    monotonic: bool,
    min_reads: usize,
    expected_writers: &'a str,
    ack_dir: &'a std::path::Path,
    reader_id: usize,
}

fn reader_cmd(exe: &std::path::Path, cfg: &ReaderCfg<'_>) -> Command {
    let mut cmd = Command::new(exe);
    cmd.args(["--exact", "child_runner", "--nocapture"])
        .env(ROLE_ENV, "reader")
        .env(NAME_ENV, cfg.name)
        .env(ID_ENV, cfg.id)
        .env(
            "DCC_MCP_SHM_MONOTONIC",
            if cfg.monotonic { "1" } else { "0" },
        )
        .env("DCC_MCP_SHM_MIN_READS", cfg.min_reads.to_string())
        .env("DCC_MCP_SHM_EXPECTED_WRITERS", cfg.expected_writers)
        .env(ACK_DIR_ENV, cfg.ack_dir)
        .env(READER_ID_ENV, cfg.reader_id.to_string());
    cmd
}

fn writer_cmd(
    exe: &std::path::Path,
    name: &str,
    id: &str,
    writer_id: u32,
    iters: u64,
    send_done: bool,
    ready_dir: &std::path::Path,
) -> Command {
    let mut cmd = Command::new(exe);
    cmd.args(["--exact", "child_runner", "--nocapture"])
        .env(ROLE_ENV, "writer")
        .env(NAME_ENV, name)
        .env(ID_ENV, id)
        .env(WRITER_ID_ENV, writer_id.to_string())
        .env(ITERS_ENV, iters.to_string())
        .env("DCC_MCP_SHM_SEND_DONE", if send_done { "1" } else { "0" })
        .env(READY_DIR_ENV, ready_dir);
    cmd
}

/// A unique temporary directory for per-writer readiness markers. Removed on
/// drop so parallel tests cannot collide or leave files behind.
struct ReadyDir(std::path::PathBuf);
impl ReadyDir {
    fn new(test: &str) -> Self {
        let path =
            env::temp_dir().join(format!("dcc-mcp-shm-ready-{}-{}", test, std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create ready dir");
        Self(path)
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for ReadyDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Wait until every expected writer has created its dedicated readiness file.
/// Unlike the shared payload, these markers cannot be overwritten by later
/// frames, so readiness cannot be missed or satisfied by a seed frame.
fn wait_for_writer_ready(ready_dir: &std::path::Path, expected_writers: &[u32]) {
    let deadline = Instant::now() + TEST_TIMEOUT;
    while Instant::now() < deadline {
        let all_ready = expected_writers
            .iter()
            .all(|w| ready_dir.join(format!("writer-{w}.ready")).exists());
        if all_ready {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("writers {expected_writers:?} never created READY markers");
}

/// Wait until every reader has acknowledged that it actually sampled the
/// required frames. Only after this may the parent publish DONE, otherwise a
/// fast writer could overwrite all frames before a reader ever starts.
fn wait_for_reader_ack(ack_dir: &std::path::Path, expected_readers: usize) {
    let deadline = Instant::now() + TEST_TIMEOUT;
    while Instant::now() < deadline {
        let all_acked =
            (0..expected_readers).all(|idx| ack_dir.join(format!("reader-{idx}.ack")).exists());
        if all_acked {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("readers 0..{expected_readers} never acknowledged verified frames");
}

#[test]
fn test_multiprocess_single_writer_three_readers_zero_torn_reads() {
    let buf = SharedBuffer::create(64 * 1024).unwrap();
    let exe = env::current_exe().unwrap();
    let name = buf.name();
    let deadline = Instant::now() + TEST_TIMEOUT;
    let ready = ReadyDir::new("single-writer");
    let ack = ReadyDir::new("single-writer-ack");

    // The guard owns every child from spawn until the end of the test, so an
    // early assertion failure or timeout still kills/reaps all of them.
    let mut guard = ChildGuard::new();
    for idx in 0..3 {
        let label = format!("reader {idx}");
        let cmd = reader_cmd(
            &exe,
            &ReaderCfg {
                name: &name,
                id: &buf.id,
                monotonic: true,
                min_reads: 10,
                expected_writers: "1",
                ack_dir: ack.path(),
                reader_id: idx,
            },
        );
        guard.spawn(label, cmd);
    }
    // The parent alone publishes DONE, after every reader has acknowledged
    // real frames. The writer's last frame can no longer be overwritten before
    // a reader observes it.
    let cmd = writer_cmd(&exe, &name, &buf.id, 1, 1500, false, ready.path());
    guard.spawn("writer", cmd);

    wait_for_writer_ready(ready.path(), &[1]);
    wait_for_reader_ack(ack.path(), 3);
    buf.write(DONE_SENTINEL).unwrap();

    let w_out = guard.wait_bounded("writer", deadline);
    assert!(
        w_out.status.success(),
        "writer failed: {}",
        String::from_utf8_lossy(&w_out.stderr)
    );

    for idx in 0..3 {
        let label = format!("reader {idx}");
        let out = guard.wait_bounded(&label, deadline);
        assert!(
            out.status.success(),
            "{label} failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn test_multiprocess_two_writers_two_readers_contention() {
    let buf = SharedBuffer::create(64 * 1024).unwrap();
    let exe = env::current_exe().unwrap();
    let name = buf.name();
    let deadline = Instant::now() + TEST_TIMEOUT;
    let ready = ReadyDir::new("two-writers");
    let ack = ReadyDir::new("two-writers-ack");

    let mut guard = ChildGuard::new();
    for idx in 0..2 {
        let label = format!("reader {idx}");
        let cmd = reader_cmd(
            &exe,
            &ReaderCfg {
                name: &name,
                id: &buf.id,
                monotonic: false,
                min_reads: 10,
                expected_writers: "1,2",
                ack_dir: ack.path(),
                reader_id: idx,
            },
        );
        guard.spawn(label, cmd);
    }
    for wid in 1u32..=2 {
        let label = format!("writer {wid}");
        let cmd = writer_cmd(&exe, &name, &buf.id, wid, 500, false, ready.path());
        guard.spawn(label, cmd);
    }

    wait_for_writer_ready(ready.path(), &[1, 2]);

    for wid in 1u32..=2 {
        let label = format!("writer {wid}");
        let out = guard.wait_bounded(&label, deadline);
        assert!(
            out.status.success(),
            "{label} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Signal both readers to exit only after they have acknowledged frames
    // from BOTH writers; a DONE published earlier could hide a whole writer.
    wait_for_reader_ack(ack.path(), 2);
    buf.write(DONE_SENTINEL).unwrap();

    for idx in 0..2 {
        let label = format!("reader {idx}");
        let out = guard.wait_bounded(&label, deadline);
        assert!(
            out.status.success(),
            "{label} failed: stdout={} stderr={}",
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
    use std::sync::mpsc;

    let id = format!("gctest{}", std::process::id());
    let exe = env::current_exe().unwrap();
    let mut guard = ChildGuard::new();
    let mut cmd = Command::new(&exe);
    cmd.args(["--exact", "child_runner", "--nocapture"])
        .env(ROLE_ENV, "hold_live")
        .env(NAME_ENV, format!("ds_{id}"))
        .env(ID_ENV, &id)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    guard.spawn("hold_live", cmd);

    // Read the READY line on a helper thread so the parent can bound the
    // handshake with recv_timeout. A child stuck before printing READY can no
    // longer block the test forever; the guard kills it on panic/timeout.
    let (_, child) = guard
        .children
        .iter_mut()
        .find(|(name, _)| name == "hold_live")
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let result = (|| -> std::io::Result<String> {
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line)? == 0 {
                    return Ok(line); // EOF: child exited before READY
                }
                if line.starts_with("READY:") {
                    return Ok(line);
                }
            }
        })();
        let _ = tx.send(result);
    });
    let line = match rx.recv_timeout(TEST_TIMEOUT) {
        Ok(Ok(line)) if line.starts_with("READY:") => line,
        Ok(Ok(other)) => panic!("child exited before READY (last line: {other:?})"),
        Ok(Err(e)) => panic!("failed to read child READY: {e}"),
        Err(e) => panic!("child READY handshake timed out: {e}"),
    };
    let parts: Vec<&str> = line.trim().split(':').collect();
    let seg_name = parts[1].to_string();
    let seg_id = parts[2].to_string();

    // While child is alive, gc_orphans(ZERO) must NOT unlink its segment.
    let _ = gc_orphans(Duration::ZERO);
    let reopened = SharedBuffer::open(&seg_name, &seg_id).expect("live segment must survive GC");
    assert_eq!(reopened.read().unwrap(), b"alive");
    drop(reopened);

    // Kill child abruptly (SIGKILL) so its Drop does not run, then wait.
    let idx = guard
        .children
        .iter()
        .position(|(name, _)| name == "hold_live")
        .unwrap();
    let (_, mut child) = guard.children.remove(idx);
    child.kill().unwrap();
    let _ = child.wait().unwrap();

    // Now sentinel lock and owner PID are dead — gc_orphans(ZERO) must unlink it.
    let removed = gc_orphans(Duration::ZERO);
    assert!(removed >= 1, "expected >= 1 orphan removed, got {removed}");
    assert!(SharedBuffer::open(&seg_name, &seg_id).is_err());
}
