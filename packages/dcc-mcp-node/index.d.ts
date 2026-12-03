export interface EmbeddedDccConfig {
  dcc_type: string;
  server_name?: string;
  server_version?: string;
  host?: string;
  port?: number;
  gateway_port?: number;
  registry_dir?: string;
  register_in_file_registry?: boolean;
  dcc_version?: string;
  scene?: string;
  display_name?: string;
  skill_paths?: string[];
  bridge_queue_depth?: number;
  metadata?: Record<string, string>;
}

export interface ToolRegistrationSpec {
  name: string;
  description: string;
  category?: string;
  tags?: string[];
  version?: string;
  input_schema?: Record<string, unknown>;
  output_schema?: Record<string, unknown>;
}

export interface RuntimeEndpointInfo {
  dcc_type: string;
  instance_id: string;
  bind_addr: string;
  port: number;
  base_url: string;
  mcp_url: string;
  is_gateway: boolean;
  registered_in_file_registry: boolean;
}

export interface ControlPlaneOptions {
  mode?: "local" | "remote";
  name?: string;
  base_url?: string;
  registry_dir?: string;
}

export interface SearchRequest {
  query?: string;
  dcc_type?: string;
  instance_id?: string;
  limit?: number;
}

export interface CallRequest {
  tool_slug: string;
  dcc_type?: string;
  instance_id?: string;
  arguments?: Record<string, unknown>;
  meta?: Record<string, unknown>;
}

export interface BatchCallItem {
  id?: string;
  tool_slug: string;
  arguments?: Record<string, unknown>;
  meta?: Record<string, unknown>;
}

export interface BatchCallRequest {
  calls: BatchCallItem[];
  continue_on_error?: boolean;
}

export interface InProcessGatewayConfig {
  host?: string;
  port?: number;
  remote_host?: string;
  remote_port?: number;
  gateway_name?: string;
  registry_dir?: string;
  stale_timeout_secs?: number;
  admin_enabled?: boolean;
  admin_path?: string;
  gateway_persist?: boolean;
  gateway_idle_timeout_secs?: number;
}

export interface GatewaySessionHandle {
  info(): { base_url: string; hosted_in_process: boolean };
  shutdown(): Promise<void>;
}

export function sdkVersion(): { package: string; version: string; napi: number };

export class DccRuntime {
  constructor(options: EmbeddedDccConfig);
  readonly dccType: string;
  registerTool(
    spec: ToolRegistrationSpec,
    handler: (params: Record<string, unknown>) => unknown | Promise<unknown>
  ): void;
  discoverSkills(): number;
  pumpMainThread(maxJobs?: number): number;
  updateScene(update?: {
    scene?: string | null;
    version?: string | null;
    displayName?: string | null;
  }): void;
  start(): Promise<RuntimeEndpointInfo>;
  dispatch(toolName: string, params?: Record<string, unknown>): Promise<Record<string, unknown>>;
  shutdown(): Promise<void>;
}

export class DccControlPlane {
  constructor(options?: ControlPlaneOptions);
  listInstances(): Promise<Record<string, unknown>>;
  search(request?: SearchRequest): Promise<Record<string, unknown>>;
  describe(toolSlug: string): Promise<Record<string, unknown>>;
  loadSkill(body: Record<string, unknown>): Promise<Record<string, unknown>>;
  call(request: CallRequest): Promise<Record<string, unknown>>;
  callBatch(request: BatchCallRequest): Promise<Record<string, unknown>>;
  reloadSkills(dccType?: string, instanceId?: string): Promise<Record<string, unknown>>;
  stopInstance(request: {
    dcc_type: string;
    instance_id: string;
    expected_owner?: string;
    expected_session?: string;
  }): Promise<Record<string, unknown>>;
  static listProfiles(profilePath?: string): Record<string, unknown>;
  static registerProfile(name: string, url: string, profilePath?: string): Record<string, unknown>;
  static selectProfile(name: string, profilePath?: string): Record<string, unknown>;
}

export function ensureGatewaySession(
  options?: InProcessGatewayConfig
): Promise<GatewaySessionHandle>;
