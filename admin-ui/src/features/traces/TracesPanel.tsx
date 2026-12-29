import { useMemo } from 'react';
import { RiRefreshLine, RiFileCopyLine } from '@remixicon/react';
import { Button } from '../../components/ui/button';
import {
  PanelHeader,
  StatusLine,
  StatusBadge,
  TimeValue,
  LatencyValue,
  groupRows,
  traceGroupLabel,
  compactId,
  compactInstanceId,
  actorLabel,
  platformLabel,
  sourceIpLabel,
  agentLabel,
  totalTraceTokens,
  isErrStatus,
  isWarnStatus,
  isOkStatus,
  latencyClass,
  firstTrust,
  trustChip,
  trustFor,
  callGroupLabel,
  responseFormatLabel,
  returnedTokensLabel,
  savedTokensLabel,
  traceLinks,
  isSlowLatency,
  traceLatency,
  formatDurationMs,
  formatTokenCount,
} from '../../admin-ui-core';
import type { TraceRow, CallRow, TraceDetailPayload, StatsPayload, Translator } from '../../admin-types';
import { TraceDetailPanel } from './TraceDetailPanel';

export type TracesPanelProps = {
  updatedAt: string;
  error?: string;
  traces: TraceRow[];
  filteredTraces: TraceRow[];
  calls: CallRow[];
  filteredCalls: CallRow[];
  tracesTab: 'traces' | 'calls';
  onTracesTabChange: (tab: 'traces' | 'calls') => void;
  onSelectTraceId: (id: string | null) => void;
  traceDetailPayload: TraceDetailPayload | null;
  traceDetail: string;
  stats: StatsPayload | null;
  onCopyText: (text: string, label: string) => void;
  onCopyIssueReport: (requestId: string) => void;
  onDownloadIssueReport: (requestId: string) => void;
  onTracesRefresh: () => void;
  onCallsRefresh: () => void;
  copiedNotice: string;
  callDetail: string;
  onExpandTraceDetail: (requestId: string) => void;
  t: Translator;
};

function TraceRoute({ trace, t }: { trace: TraceRow; t: Translator }) {
  const agent = agentLabel(trace);
  const nodes = [
    agent === '-' ? null : agent,
    trace.tool || t('traces.chain.tool'),
    trace.dcc_type || t('traces.chain.gateway'),
    compactInstanceId(trace.instance_id) === '-' ? null : compactInstanceId(trace.instance_id),
  ].filter((node): node is string => Boolean(node));

  return (
    <span className="trace-item-route" aria-label={t('traces.chain.label')}>
      {nodes.map((node, index) => (
        <span key={`${node}-${index}`}>
          {index > 0 ? <i aria-hidden="true">→</i> : null}
          <span>{node}</span>
        </span>
      ))}
    </span>
  );
}

export function TracesPanel({
  updatedAt,
  error,
  traces,
  filteredTraces,
  calls,
  filteredCalls,
  tracesTab,
  onTracesTabChange,
  onSelectTraceId,
  traceDetailPayload,
  traceDetail,
  stats,
  onCopyText,
  onCopyIssueReport,
  onDownloadIssueReport,
  onTracesRefresh,
  onCallsRefresh,
  copiedNotice,
  callDetail,
  onExpandTraceDetail,
  t,
}: TracesPanelProps) {
  const slowTraces = useMemo(
    () =>
      [...traces]
        .filter((trace) => trace.total_ms != null)
        .sort((a, b) => traceLatency(b) - traceLatency(a))
        .slice(0, 8),
    [traces]
  );

  const slowTraceCount = useMemo(
    () => traces.filter((trace) => isSlowLatency(trace.total_ms)).length,
    [traces]
  );

  const traceByRequest = useMemo(() => {
    const rows = new Map<string, TraceRow>();
    for (const trace of traces) {
      rows.set(trace.request_id, trace);
    }
    return rows;
  }, [traces]);

  const slowLatencyDetail = useMemo(() => {
    const slowest = slowTraces[0];
    if (!slowest) {
      return t('stats.detail.slowTraces', { count: slowTraceCount });
    }
    const span = slowest.slowest_span_name
      ? t('traces.detail.slowestSpan', {
          name: slowest.slowest_span_name,
          duration: formatDurationMs(slowest.slowest_span_ms),
        })
      : t('stats.detail.noSlowestSpan');
    return t('stats.detail.slowestTrace', {
      id: compactId(slowest.request_id),
      latency: formatDurationMs(slowest.total_ms),
      span,
    });
  }, [slowTraceCount, slowTraces, t]);

  const latencyThresholdDetail = useMemo(
    () =>
      t('common.detail.slowThreshold', {
        slow: formatDurationMs(1000),
        tail: formatDurationMs(5000),
      }),
    [t]
  );

  const traceSummary = useMemo(() => {
    const ok = traces.filter((trace) => isOkStatus(trace.status)).length;
    const failed = traces.filter((trace) => isErrStatus(trace.status)).length;
    const p95 = stats?.latency_ms?.p95_ms ?? stats?.p95_ms ?? null;
    const p99 = stats?.latency_ms?.p99_ms ?? null;
    const agentContext = traces.filter((trace) => agentLabel(trace) !== '-').length;
    const spans = traces.reduce((sum, trace) => sum + (trace.span_count ?? 0), 0);
    const slow = traces.filter((trace) => isSlowLatency(trace.total_ms)).length;
    const sumRecorded = (values: Array<number | null | undefined>) => {
      const recorded = values.filter((value): value is number => value != null && Number.isFinite(value));
      return recorded.length ? recorded.reduce((sum, value) => sum + value, 0) : null;
    };
    const totalTokens = sumRecorded(traces.map(totalTraceTokens));
    const totalInputTokens = sumRecorded(traces.map((trace) => trace.input_tokens));
    const totalOutputTokens = sumRecorded(traces.map((trace) => trace.output_tokens));
    return {
      ok,
      failed,
      p95,
      p99,
      slow,
      agentContext,
      spans,
      totalTokens,
      totalInputTokens,
      totalOutputTokens,
    };
  }, [stats, traces]);

  const callLabels = {
    time: t('common.table.time'),
    request: t('common.table.request'),
    tool: t('common.table.tool'),
    appType: t('common.table.appType'),
    instance: t('common.table.instance'),
    actor: t('common.table.actor'),
    agent: t('calls.table.agent'),
    platform: t('common.table.platform'),
    sourceIp: t('common.table.sourceIp'),
    transport: t('calls.table.transport'),
    format: t('calls.table.format'),
    returned: t('calls.table.returned'),
    saved: t('calls.table.saved'),
    status: t('common.table.status'),
    error: t('calls.table.error'),
    ms: t('common.table.ms'),
    detail: t('calls.table.detail'),
  };

  return (
    <section className="panel active traces-panel" data-panel="traces">
      <PanelHeader
        title={tracesTab === 'traces' ? t('traces.title') : t('calls.title')}
        meta={t('traces.meta')}
        action={
          <div className="table-actions">
            <nav className="discover-tabs traces-subnav" role="tablist" aria-label={t('navigation.tracesTab.meta')}>
              <button
                className={tracesTab === 'traces' ? 'discover-tab active' : 'discover-tab'}
                role="tab"
                aria-selected={tracesTab === 'traces'}
                type="button"
                onClick={() => onTracesTabChange('traces')}
              >
                {t('navigation.tracesTab.traces')}
              </button>
              <button
                className={tracesTab === 'calls' ? 'discover-tab active' : 'discover-tab'}
                role="tab"
                aria-selected={tracesTab === 'calls'}
                type="button"
                onClick={() => onTracesTabChange('calls')}
              >
                {t('navigation.tracesTab.calls')}
              </button>
            </nav>
            {tracesTab === 'traces' ? (
              <Button type="button" size="sm" onClick={onTracesRefresh}>
                <RiRefreshLine data-icon="inline-start" aria-hidden="true" />
                {t('action.refresh')}
              </Button>
            ) : (
              <Button type="button" size="sm" onClick={onCallsRefresh}>
                <RiRefreshLine data-icon="inline-start" aria-hidden="true" />
                {t('action.refresh')}
              </Button>
            )}
          </div>
        }
      />
      <StatusLine text={copiedNotice || updatedAt} error={error} />
      {tracesTab === 'traces' ? (
        <>
          <div className="trace-metrics">
            <span>{t('common.metric.visible')} <strong>{filteredTraces.length} / {traces.length}</strong></span>
            <span>OK <strong>{traceSummary.ok}</strong></span>
            <span className={traceSummary.failed ? 'has-failures' : ''}>{t('workflows.metric.failed')} <strong>{traceSummary.failed}</strong></span>
            <span>{t('debug.metric.latency')} <strong>{formatDurationMs(traceSummary.p95)}</strong></span>
            <details className="trace-extra-metrics">
              <summary>{t('traces.detail.moreMetrics')}</summary>
              <dl>
                <div><dt>{t('stats.metric.p99Latency')}</dt><dd>{formatDurationMs(traceSummary.p99)}<small>{latencyThresholdDetail}</small></dd></div>
                <div><dt>{t('stats.metric.slowCalls')}</dt><dd>{traceSummary.slow}<small>{slowLatencyDetail}</small></dd></div>
                <div><dt>{t('traces.metric.totalTokens')}</dt><dd>{formatTokenCount(traceSummary.totalTokens)}<small>{t('traces.detail.inputOutput', { input: formatTokenCount(traceSummary.totalInputTokens), output: formatTokenCount(traceSummary.totalOutputTokens) })}</small></dd></div>
                <div><dt>{t('traces.metric.agentContext')}</dt><dd>{t('traces.detail.agentCoverage', { count: traceSummary.agentContext, total: traces.length })}</dd></div>
                <div><dt>{t('traces.metric.spans')}</dt><dd>{traceSummary.spans}</dd></div>
              </dl>
            </details>
          </div>
          {traces.length === 0 ? (
            <p className="empty">{t('traces.empty.none')}</p>
          ) : filteredTraces.length === 0 ? (
            <p className="empty">{t('traces.empty.search')}</p>
          ) : (
            <div className="trace-layout">
              <div className="trace-list">
                {Array.from(groupRows(filteredTraces, traceGroupLabel).entries())
                  .sort(([a], [b]) => a.localeCompare(b))
                  .map(([group, groupTraces]) => (
                    <div key={group} className="trace-group">
                      <div className="trace-group-head">
                        <h3>{group}</h3>
                        <span>{groupTraces.length}</span>
                      </div>
                      {groupTraces.map((trace) => (
                        <button
                          key={trace.request_id}
                          className={`trace-item ${
                            isErrStatus(trace.status)
                              ? 'err'
                              : isWarnStatus(trace.status)
                              ? 'warn'
                              : isOkStatus(trace.status)
                              ? 'ok'
                              : ''
                          } ${latencyClass(trace.total_ms)}`}
                          type="button"
                          aria-current={traceDetailPayload?.request_id === trace.request_id ? 'true' : undefined}
                          onClick={() => onSelectTraceId(trace.request_id)}
                        >
                          <span className="trace-item-main">
                            <strong>{trace.tool}</strong>
                            <TraceRoute trace={trace} t={t} />
                            <span>
                              {compactId(trace.request_id)} - {compactInstanceId(trace.instance_id)} -{' '}
                              <TimeValue value={trace.timestamp} /> - {trace.transport ?? '?'}
                            </span>
                            <span className="trace-item-signal">
                              {t('traces.chain.spans', { count: trace.span_count ?? 0 })}
                              {' · '}
                              {t('traces.chain.tokens', { count: formatTokenCount(totalTraceTokens(trace)) })}
                            </span>
                            {agentLabel(trace) !== '-' ? <span>{agentLabel(trace)}</span> : null}
                          </span>
                          <span className="trace-item-side">
                            <StatusBadge value={trace.status} />
                            <LatencyValue value={trace.total_ms} t={t} />
                          </span>
                        </button>
                      ))}
                    </div>
                  ))}
              </div>
              <TraceDetailPanel
                trace={traceDetailPayload}
                record={traceByRequest.get(traceDetailPayload?.request_id ?? '')}
                fallback={traceDetail}
                t={t}
                onCopy={onCopyText}
                onCopyIssueReport={onCopyIssueReport}
                onDownloadIssueReport={onDownloadIssueReport}
              />
            </div>
          )}
        </>
      ) : (
        <>
          {calls.length === 0 ? (
            <p className="empty">{t('calls.empty.none')}</p>
          ) : filteredCalls.length === 0 ? (
            <p className="empty">{t('calls.empty.search')}</p>
          ) : (
            Array.from(groupRows(filteredCalls, callGroupLabel).entries())
              .sort(([a], [b]) => a.localeCompare(b))
              .map(([group, groupCalls]) => (
                <div key={group} className="group-block table-scroll calls-group" role="region" aria-label={group} tabIndex={0}>
                  <h3 className="group-title">{group}</h3>
                  <table className="record-table">
                    <thead>
                      <tr>
                        {Object.entries(callLabels).map(([key, label]) => <th key={key}>{label}</th>)}
                      </tr>
                    </thead>
                    <tbody>
                      {groupCalls.map((call) => {
                        const trace = traceByRequest.get(call.request_id);
                        const slowestSpan = trace?.slowest_span_name
                          ? t('traces.detail.slowestSpan', {
                              name: trace.slowest_span_name,
                              duration: formatDurationMs(trace.slowest_span_ms),
                            })
                          : '';
                        return (
                          <tr key={call.request_id} className={`latency-row ${latencyClass(call.duration_ms)}`}>
                            <td data-label={callLabels.time}>
                              <TimeValue value={call.timestamp} />
                            </td>
                            <td data-label={callLabels.request}>
                              <Button
                                variant="secondary"
                                size="xs"
                                type="button"
                                title={call.request_id}
                                onClick={() => onSelectTraceId(call.request_id)}
                              >
                                {call.request_id.slice(0, 12)}
                              </Button>
                            </td>
                            <td data-label={callLabels.tool}>{call.tool}</td>
                            <td data-label={callLabels.appType}>{call.dcc_type}</td>
                            <td data-label={callLabels.instance}>{compactInstanceId(call.instance_id)}</td>
                            <td data-label={callLabels.actor} title={call.actor_id ?? call.auth_subject ?? ''}>
                              <span className="trust-cell">
                                {actorLabel(call)}
                                {trustChip(
                                  firstTrust(call, ['actor_name', 'actor_id', 'actor_email_hash', 'auth_subject'])
                                )}
                              </span>
                            </td>
                            <td data-label={callLabels.agent} title={call.agent_id ?? call.agent_name ?? ''}>{agentLabel(call)}</td>
                            <td data-label={callLabels.platform} title={[call.client_platform, call.client_os, call.client_host].filter(Boolean).join(' / ')}>
                              <span className="trust-cell">
                                {platformLabel(call)}
                                {trustChip(firstTrust(call, ['client_platform', 'client_os', 'client_host']))}
                              </span>
                            </td>
                            <td data-label={callLabels.sourceIp}>
                              <span className="trust-cell">
                                {sourceIpLabel(call)}
                                {trustChip(trustFor(call, 'source_ip'))}
                              </span>
                            </td>
                            <td data-label={callLabels.transport}>{call.transport ?? '-'}</td>
                            <td data-label={callLabels.format}>{responseFormatLabel(call)}</td>
                            <td data-label={callLabels.returned}>{returnedTokensLabel(call)}</td>
                            <td data-label={callLabels.saved}>{savedTokensLabel(call)}</td>
                            <td data-label={callLabels.status}>
                              <StatusBadge value={call.status} />
                            </td>
                            <td data-label={callLabels.error} title={call.error ?? ''}>{call.error ? call.error.slice(0, 80) : '-'}</td>
                            <td data-label={callLabels.ms} className="latency-cell">
                              <LatencyValue value={call.duration_ms} t={t} />
                              {slowestSpan ? <div className="latency-subtext">{slowestSpan}</div> : null}
                            </td>
                            <td>
                              <div className="table-actions">
                                <Button
                                  variant="secondary"
                                  size="xs"
                                  type="button"
                                  onClick={() => onExpandTraceDetail(call.request_id)}
                                >
                                  {t('calls.action.expand')}
                                </Button>
                                <Button
                                  variant="outline"
                                  size="xs"
                                  type="button"
                                  onClick={() =>
                                    void onCopyText(
                                      traceLinks(call.request_id, call.links).admin_trace_url ?? '',
                                      'trace URL'
                                    )
                                  }
                                >
                                  <RiFileCopyLine data-icon="inline-start" aria-hidden="true" />
                                  {t('traces.action.copyUrl')}
                                </Button>
                                <Button
                                  variant="outline"
                                  size="xs"
                                  type="button"
                                  onClick={() => onCopyIssueReport(call.request_id)}
                                >
                                  <RiFileCopyLine data-icon="inline-start" aria-hidden="true" />
                                  {t('traces.action.copyIssueJson')}
                                </Button>
                              </div>
                            </td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                </div>
              ))
          )}
          <pre className="empty">{callDetail}</pre>
        </>
      )}
    </section>
  );
}
