import { RiRefreshLine } from '@remixicon/react';
import { Button } from '../../components/ui/button';
import { PanelHeader, StatusBadge, StatusLine, TimeValue } from '../../admin-ui-core';
import type { ActivityEvent, NavigateOptions, Panel, Translator } from '../../admin-types';
import './activity.css';

export type ActivityPanelProps = {
  updatedAt: string;
  error?: string;
  activity: ActivityEvent[];
  filteredActivity: ActivityEvent[];
  onGoToPanel: (panel: Panel, opts?: NavigateOptions) => void;
  onRefresh: () => void;
  t: Translator;
};

export function ActivityPanel({
  updatedAt,
  error,
  activity,
  filteredActivity,
  onGoToPanel,
  onRefresh,
  t,
}: ActivityPanelProps) {
  const activityLabels = {
    time: t('common.table.time'),
    status: t('common.table.status'),
    kind: t('common.table.kind'),
    message: t('common.table.message'),
    dcc: t('common.table.dcc'),
    actor: t('common.table.actor'),
    platform: t('common.table.platform'),
    sourceIp: t('common.table.sourceIp'),
    request: t('common.table.request'),
    ms: t('common.table.ms'),
  };

  return (
    <section className="panel active activity-panel">
      <PanelHeader
        title={t('activity.title')}
        action={
          <Button type="button" size="sm" onClick={onRefresh}>
            <RiRefreshLine data-icon="inline-start" aria-hidden="true" />
            {t('action.refresh')}
          </Button>
        }
      />
      <StatusLine text={updatedAt} error={error} />
      {activity.length === 0 ? (
        <p className="empty">{t('activity.empty.none')}</p>
      ) : filteredActivity.length === 0 ? (
        <p className="empty">{t('activity.empty.search')}</p>
      ) : (
        <table className="record-table">
          <thead>
            <tr>
              {Object.entries(activityLabels).map(([key, label]) => <th key={key}>{label}</th>)}
            </tr>
          </thead>
          <tbody>
            {filteredActivity.map((event) => {
              const requestId = event.correlation?.request_id;
              return (
                <tr key={event.event_id}>
                  <td>
                    <TimeValue value={event.timestamp} />
                  </td>
                  <td>
                    <StatusBadge value={event.status} />
                  </td>
                  <td data-label={activityLabels.kind}>{event.kind}</td>
                  <td data-label={activityLabels.message} className="activity-message" title={event.message}>{event.message}</td>
                  <td data-label={activityLabels.dcc}>{event.correlation?.dcc_type ?? '-'}</td>
                  <td data-label={activityLabels.actor}>{event.correlation?.actor_name ?? event.correlation?.actor_id ?? '-'}</td>
                  <td data-label={activityLabels.platform}>{event.correlation?.client_platform ?? '-'}</td>
                  <td data-label={activityLabels.sourceIp}>{event.correlation?.source_ip ?? '-'}</td>
                  <td data-label={activityLabels.request}>
                    {requestId ? (
                      <Button
                        variant="secondary"
                        size="xs"
                        type="button"
                        title={requestId}
                        onClick={() => onGoToPanel('traces', { traceId: requestId })}
                      >
                        {requestId.slice(0, 12)}
                      </Button>
                    ) : (
                      '-'
                    )}
                  </td>
                  <td data-label={activityLabels.ms}>{event.duration_ms ?? '-'}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
    </section>
  );
}
