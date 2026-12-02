import type {
  AnalyticsHeatmapCell,
  AnalyticsOverview,
  AnalyticsTimeseriesPoint,
  HealthPayload,
  NodeStateSnapshot,
  NodeTransitionEvent,
  ReliabilityPayload,
  WorkflowRow,
} from '../admin-types';

export interface ObservabilityClientOptions {
  /** Gateway HTTP origin or prefix (e.g. `http://127.0.0.1:9765`). Defaults to same-origin `''`. */
  baseUrl?: string;
  /** Optional bearer token appended as `Authorization: Bearer <token>` on REST requests. */
  token?: string;
  /** Request timeout in milliseconds. Defaults to `15_000`. */
  timeoutMs?: number;
  /** Injectable fetch implementation for Node/test environments. */
  fetchImpl?: typeof fetch;
  /** Injectable EventSource factory for non-browser / desktop environments. */
  eventSourceFactory?: (url: string) => EventSource;
}

export interface ObservabilitySseEvent<T = unknown> {
  type: string;
  topic?: string;
  id?: string;
  seq?: number;
  replayed?: boolean;
  data: T;
}

export interface SubscribeEventsOptions {
  topics?: string[];
  sinceSeq?: number;
  onEvent: (event: ObservabilitySseEvent) => void;
  onError?: (err: Event) => void;
}

export class ObservabilityApiError extends Error {
  readonly status: number;
  readonly path: string;
  readonly payload?: unknown;

  constructor(message: string, status: number, path: string, payload?: unknown) {
    super(message);
    this.name = 'ObservabilityApiError';
    this.status = status;
    this.path = path;
    this.payload = payload;
  }
}

/**
 * Typed client for DCC-MCP Gateway's versioned `/v1/observability/*` and `/v1/events` APIs.
 *
 * Designed for external desktop apps (`dcc-mcp-desktop`), IDE extensions, and studio dashboards.
 */
export class DccObservabilityClient {
  private readonly baseUrl: string;
  private readonly token?: string;
  private readonly timeoutMs: number;
  private readonly fetchImpl: typeof fetch;
  private readonly eventSourceFactory?: (url: string) => EventSource;

  constructor(options: ObservabilityClientOptions = {}) {
    this.baseUrl = (options.baseUrl ?? '').replace(/\/+$/, '');
    this.token = options.token;
    this.timeoutMs = options.timeoutMs ?? 15_000;
    this.fetchImpl = options.fetchImpl ?? ((input, init) => fetch(input, init));
    this.eventSourceFactory = options.eventSourceFactory;
  }

  private url(path: string, query?: Record<string, string | number | undefined>): string {
    const params = new URLSearchParams();
    if (query) {
      for (const [k, v] of Object.entries(query)) {
        if (v !== undefined && v !== '') {
          params.set(k, String(v));
        }
      }
    }
    const qs = params.toString();
    return `${this.baseUrl}${path}${qs ? `?${qs}` : ''}`;
  }

  private async requestJson<T>(
    path: string,
    init: RequestInit = {},
    query?: Record<string, string | number | undefined>,
  ): Promise<T> {
    const headers = new Headers(init.headers);
    if (!headers.has('Accept')) {
      headers.set('Accept', 'application/json');
    }
    if (this.token && !headers.has('Authorization')) {
      headers.set('Authorization', `Bearer ${this.token}`);
    }

    const res = await this.fetchImpl(this.url(path, query), {
      ...init,
      headers,
      signal: init.signal ?? AbortSignal.timeout(this.timeoutMs),
    });

    const text = await res.text();
    let parsed: unknown = undefined;
    if (text) {
      try {
        parsed = JSON.parse(text);
      } catch {
        parsed = text;
      }
    }
    if (!res.ok) {
      throw new ObservabilityApiError(
        `Request to ${path} failed with status ${res.status}`,
        res.status,
        path,
        parsed,
      );
    }
    return parsed as T;
  }

  getNodes(): Promise<NodeStateSnapshot> {
    return this.requestJson<NodeStateSnapshot>('/v1/observability/nodes');
  }

  getNodeTransitions(options: { sinceSeq?: number; limit?: number } = {}): Promise<{
    revision: number;
    total: number;
    transitions: NodeTransitionEvent[];
  }> {
    return this.requestJson('/v1/observability/nodes/transitions', {}, {
      since_seq: options.sinceSeq,
      limit: options.limit,
    });
  }

  getHealth(): Promise<HealthPayload> {
    return this.requestJson<HealthPayload>('/v1/observability/health');
  }

  getReliability(): Promise<ReliabilityPayload> {
    return this.requestJson<ReliabilityPayload>('/v1/observability/reliability');
  }

  getAnalyticsOverview(range = '30d'): Promise<AnalyticsOverview> {
    return this.requestJson<AnalyticsOverview>('/v1/observability/analytics/overview', {}, { range });
  }

  getAnalyticsTimeseries(
    range = '30d',
    granularity: 'day' | 'hour' = 'day',
  ): Promise<{ range: string; granularity: string; data_source?: string; series: AnalyticsTimeseriesPoint[] }> {
    return this.requestJson('/v1/observability/analytics/timeseries', {}, { range, granularity });
  }

  getAnalyticsHeatmap(range = '30d'): Promise<{
    range: string;
    data_source?: string;
    heatmap: AnalyticsHeatmapCell[];
  }> {
    return this.requestJson('/v1/observability/analytics/heatmap', {}, { range });
  }

  getWorkflows(limit = 200): Promise<{ total: number; workflows: WorkflowRow[] }> {
    return this.requestJson('/v1/observability/workflows', {}, { limit });
  }

  refreshTools(): Promise<{
    refreshed: boolean;
    index_revision: number;
    last_refresh_at_ms: number;
    total: number;
  }> {
    return this.requestJson('/v1/observability/tools/refresh', { method: 'POST' });
  }

  refreshSkills(): Promise<{
    refreshed: boolean;
    index_revision: number;
    last_refresh_at_ms: number;
    total: number;
  }> {
    return this.requestJson('/v1/observability/skills/refresh', { method: 'POST' });
  }

  subscribeEvents(options: SubscribeEventsOptions): () => void {
    const sseUrl = this.url('/v1/events', {
      topics: options.topics?.length ? options.topics.join(',') : undefined,
      since_seq: options.sinceSeq,
    });
    const es = this.eventSourceFactory
      ? this.eventSourceFactory(sseUrl)
      : new EventSource(sseUrl);

    const handleMessage = (event: MessageEvent) => {
      const eventType = (event as MessageEvent & { type?: string }).type || 'message';
      try {
        const parsed = JSON.parse(event.data) as ObservabilitySseEvent;
        options.onEvent({
          type: parsed.type ?? eventType,
          topic: parsed.topic ?? eventType,
          id: parsed.id ?? event.lastEventId,
          seq: parsed.seq,
          replayed: parsed.replayed,
          data: parsed.data ?? parsed,
        });
      } catch {
        // Ignore malformed non-JSON messages.
      }
    };

    es.onmessage = handleMessage;
    for (const topic of options.topics ?? []) {
      es.addEventListener(topic, handleMessage as EventListener);
    }
    if (options.onError) {
      es.onerror = options.onError;
    }

    return () => {
      es.close();
    };
  }
}
