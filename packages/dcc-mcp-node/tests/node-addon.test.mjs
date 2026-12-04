import assert from "node:assert/strict";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const { DccRuntime, DccControlPlane, ensureGatewaySession, sdkVersion } = require("../index.js");

async function pickFreePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      const port = typeof addr === "object" && addr ? addr.port : 0;
      srv.close((err) => (err ? reject(err) : resolve(port)));
    });
    srv.on("error", reject);
  });
}

// Shutdown cancels the background FileRegistry writers, but a writer already
// running on the blocking pool can still finish its current diagnostics
// publish after the abort. That write recreates the diagnostics directory
// while rmSync is walking it, which surfaces as ENOTEMPTY on Windows.
// Retry the removal for a short, bounded window so teardown is deterministic.
async function removeRegistryDir(dir) {
  const maxAttempts = 20;
  for (let attempt = 0; ; attempt++) {
    try {
      fs.rmSync(dir, { recursive: true, force: true });
      return;
    } catch (error) {
      if (error.code !== "ENOTEMPTY" || attempt >= maxAttempts) throw error;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  }
}

test("native @dcc-mcp/node addon embeds multi-DCC runtime, FileRegistry, and in-process gateway without subprocesses", async () => {
  const ver = sdkVersion();
  assert.equal(ver.package, "dcc-mcp-node");
  assert.equal(ver.napi, 8);

  const regDir = fs.mkdtempSync(path.join(os.tmpdir(), "dcc-mcp-node-e2e-"));
  try {
    const unreal = new DccRuntime({
      dcc_type: "unreal",
      registry_dir: regDir,
      scene: "/Game/Maps/Showcase.umap",
      dcc_version: "5.5.1",
      display_name: "UE5-NodeHost",
    });
    assert.equal(unreal.dccType, "unreal");

    unreal.registerTool(
      {
        name: "unreal_actor__spawn",
        description: "Spawn actor via in-process Node.js callback",
        input_schema: {
          type: "object",
          required: ["actor"],
          properties: { actor: { type: "string" } },
        },
      },
      async (params) => ({
        spawned: true,
        actor: params.actor,
        pid: process.pid,
      })
    );

    const endpoint = await unreal.start();
    assert.equal(endpoint.dcc_type, "unreal");
    assert.equal(endpoint.registered_in_file_registry, true);

    // 1. Local FileRegistry discovery & direct MCP call via DccControlPlane (zero CLI subprocess)
    const localCp = new DccControlPlane({ mode: "local", registry_dir: regDir });
    const list = await localCp.listInstances();
    assert.equal(list.total, 1);
    assert.equal(list.instances[0].dcc_type, "unreal");

    const search = await localCp.search({ dcc_type: "unreal", query: "spawn" });
    assert.equal(search.total, 1);
    const slug = search.hits[0].slug;

    const callRes = await localCp.call({
      tool_slug: slug,
      arguments: { actor: "BP_CineCamera" },
    });
    assert.equal(callRes.success, true);
    const inner = JSON.parse(callRes.result.content[0].text);
    assert.equal(inner.spawned, true);
    assert.equal(inner.actor, "BP_CineCamera");
    assert.equal(inner.pid, process.pid);

    // 2. In-process Gateway hosting + attach check
    const gwPort = await pickFreePort();
    const gwPrimary = await ensureGatewaySession({
      host: "127.0.0.1",
      port: gwPort,
      registry_dir: regDir,
      admin_enabled: false,
    });
    assert.equal(gwPrimary.info().hosted_in_process, true);

    const gwSecondary = await ensureGatewaySession({
      host: "127.0.0.1",
      port: gwPort,
      registry_dir: regDir,
      admin_enabled: false,
    });
    assert.equal(gwSecondary.info().hosted_in_process, false);

    await gwSecondary.shutdown();
    await gwPrimary.shutdown();
    await unreal.shutdown();
  } finally {
    await removeRegistryDir(regDir);
  }
});
