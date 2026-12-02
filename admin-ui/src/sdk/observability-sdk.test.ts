import { describe, expect, it, vi } from 'vitest';
import { DccObservabilityClient, ObservabilityApiError } from './observability-sdk';

describe('DccObservabilityClient', () => {
  it('constructs /v1/observability requests with optional bearer auth and query params', async () => {
    const fetchMock = vi.fn(async (_input: RequestInfo | URL, _init?: RequestInit) => (
      new Response(JSON.stringify({ revision: 7, total: 1, transitions: [] }), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      })
    ));

    const client = new DccObservabilityClient({
      baseUrl: 'http://127.0.0.1:9765/',
      token: 'secret-token',
      fetchImpl: fetchMock as unknown as typeof fetch,
    });

    const result = await client.getNodeTransitions({ sinceSeq: 4, limit: 25 });
    expect(result.revision).toBe(7);

    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [reqUrl, reqInit] = fetchMock.mock.calls[0];
    expect(reqUrl).toBe('http://127.0.0.1:9765/v1/observability/nodes/transitions?since_seq=4&limit=25');
    const headers = reqInit?.headers as Headers;
    expect(headers.get('Authorization')).toBe('Bearer secret-token');
  });

  it('throws ObservabilityApiError with parsed status and payload on HTTP failure', async () => {
    const fetchMock = vi.fn(async () => (
      new Response(JSON.stringify({ error: 'unauthorized' }), {
        status: 401,
        headers: { 'Content-Type': 'application/json' },
      })
    ));

    const client = new DccObservabilityClient({
      fetchImpl: fetchMock as unknown as typeof fetch,
    });

    await expect(client.getHealth()).rejects.toMatchObject({
      name: 'ObservabilityApiError',
      status: 401,
      path: '/v1/observability/health',
      payload: { error: 'unauthorized' },
    });
    expect(new ObservabilityApiError('msg', 500, '/x')).toBeInstanceOf(Error);
  });

  it('subscribes to /v1/events with topics and since_seq and unsubscribes cleanly', () => {
    const listeners = new Map<string, Array<(ev: MessageEvent) => void>>();
    const closeSpy = vi.fn();
    let capturedUrl = '';

    const fakeEs = {
      onmessage: null as ((ev: MessageEvent) => void) | null,
      onerror: null as ((ev: Event) => void) | null,
      addEventListener: (topic: string, fn: (ev: MessageEvent) => void) => {
        const list = listeners.get(topic) ?? [];
        list.push(fn);
        listeners.set(topic, list);
      },
      close: closeSpy,
    } as unknown as EventSource;

    const client = new DccObservabilityClient({
      baseUrl: 'http://127.0.0.1:9765',
      eventSourceFactory: (url) => {
        capturedUrl = url;
        return fakeEs;
      },
    });

    const received: unknown[] = [];
    const unsubscribe = client.subscribeEvents({
      topics: ['node.transition', 'contention'],
      sinceSeq: 12,
      onEvent: (ev) => received.push(ev),
    });

    expect(capturedUrl).toBe(
      'http://127.0.0.1:9765/v1/events?topics=node.transition%2Ccontention&since_seq=12',
    );
    const handler = listeners.get('node.transition')?.[0];
    expect(handler).toBeDefined();
    handler!(new MessageEvent('node.transition', {
      data: JSON.stringify({
        type: 'node.transition',
        topic: 'node.transition',
        id: '13',
        seq: 13,
        replayed: true,
        data: { dcc_type: 'maya' },
      }),
    }));
    expect(received).toEqual([
      {
        type: 'node.transition',
        topic: 'node.transition',
        id: '13',
        seq: 13,
        replayed: true,
        data: { dcc_type: 'maya' },
      },
    ]);

    unsubscribe();
    expect(closeSpy).toHaveBeenCalledTimes(1);
  });
});
