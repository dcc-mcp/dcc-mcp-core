"use strict";

const fs = require("node:fs");
const path = require("node:path");

function loadNativeAddon() {
  const candidates = [
    process.env.DCC_MCP_NODE_BINARY,
    path.join(__dirname, `dcc-mcp-node.${process.platform}-${process.arch}.node`),
    path.join(__dirname, "dcc-mcp-node.node"),
  ].filter(Boolean);

  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) {
      return require(candidate);
    }
  }

  throw new Error(
    "Native @dcc-mcp/node addon (.node) not found. Run `npm --prefix packages/dcc-mcp-node run build:debug` " +
      "or set DCC_MCP_NODE_BINARY to the compiled .node path."
  );
}

const native = loadNativeAddon();

class DccRuntime {
  constructor(options) {
    if (!options || typeof options !== "object" || !options.dcc_type) {
      throw new TypeError("DccRuntime requires an options object with non-empty `dcc_type`");
    }
    this._raw = new native.JsDccRuntime(JSON.stringify(options));
  }

  get dccType() {
    return this._raw.dccType;
  }

  registerTool(spec, handler) {
    if (!spec || typeof spec !== "object" || !spec.name) {
      throw new TypeError("registerTool requires a spec object with `name`");
    }
    if (typeof handler !== "function") {
      throw new TypeError("registerTool requires a function handler");
    }
    this._raw.registerTool(JSON.stringify(spec), (err, paramsJson) => {
      if (err) {
        return Promise.reject(err);
      }
      return Promise.resolve()
        .then(() => handler(JSON.parse(paramsJson || "{}")))
        .then((result) => JSON.stringify(result === undefined ? { ok: true } : result));
    });
  }

  discoverSkills() {
    return this._raw.discoverSkills();
  }

  pumpMainThread(maxJobs = 16) {
    return this._raw.pumpMainThread(maxJobs);
  }

  updateScene({ scene = null, version = null, displayName = null } = {}) {
    this._raw.updateScene(scene, version, displayName);
  }

  start() {
    return this._raw.start();
  }

  dispatch(toolName, params = {}) {
    return this._raw.dispatch(toolName, params);
  }

  shutdown() {
    return this._raw.shutdown();
  }
}

class DccControlPlane {
  constructor(options = undefined) {
    this._raw = new native.JsDccControlPlane(options ? JSON.stringify(options) : undefined);
  }

  listInstances() {
    return this._raw.listInstances();
  }

  search(request = undefined) {
    return this._raw.search(request ? JSON.stringify(request) : undefined);
  }

  describe(toolSlug) {
    return this._raw.describe(toolSlug);
  }

  loadSkill(body) {
    return this._raw.loadSkill(body);
  }

  call(request) {
    return this._raw.call(JSON.stringify(request));
  }

  callBatch(request) {
    return this._raw.callBatch(JSON.stringify(request));
  }

  reloadSkills(dccType = undefined, instanceId = undefined) {
    return this._raw.reloadSkills(dccType, instanceId);
  }

  stopInstance(request) {
    return this._raw.stopInstance(JSON.stringify(request));
  }

  static listProfiles(profilePath = undefined) {
    return native.JsDccControlPlane.listProfiles(profilePath);
  }

  static registerProfile(name, url, profilePath = undefined) {
    return native.JsDccControlPlane.registerProfile(name, url, profilePath);
  }

  static selectProfile(name, profilePath = undefined) {
    return native.JsDccControlPlane.selectProfile(name, profilePath);
  }
}

async function ensureGatewaySession(options = undefined) {
  const raw = await native.ensureGatewaySession(options ? JSON.stringify(options) : undefined);
  return {
    info() {
      return raw.info();
    },
    shutdown() {
      return raw.shutdown();
    },
  };
}

module.exports = {
  sdkVersion: native.sdkVersion,
  DccRuntime,
  DccControlPlane,
  ensureGatewaySession,
  native,
};
