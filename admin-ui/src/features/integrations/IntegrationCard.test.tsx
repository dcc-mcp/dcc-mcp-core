import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { IntegrationEntry, IntegrationKind } from '../../admin-types';
import openTelemetryIcon from '../../assets/integration-icons/opentelemetry.svg';
import sentryIcon from '../../assets/integration-icons/sentry.svg';
import webhookIcon from '../../assets/integration-icons/webhook.svg';
import { createTranslator } from '../../i18n';
import { IntegrationCard } from './IntegrationCard';

afterEach(cleanup);
const t = createTranslator('en');

function renderCard(kind: IntegrationKind, config: IntegrationEntry['config'] = {}) {
  const onEdit = vi.fn();
  const entry: IntegrationEntry = {
    kind, status: 'active', label: kind, description: '', config, env_locked_fields: [],
  };
  render(<IntegrationCard entry={entry} onEdit={onEdit} t={t} />);
  return onEdit;
}

describe('IntegrationCard', () => {
  it.each([
    ['sentry', sentryIcon],
    ['webhooks', webhookIcon],
    ['otlp', openTelemetryIcon],
  ] as const)('uses a decorative local icon for %s and edits the same integration', (kind, icon) => {
    const onEdit = renderCard(kind);
    const image = screen.getByRole('article').querySelector('img');
    expect(image).toHaveAttribute('alt', '');
    expect(image).toHaveAttribute('src', icon);
    fireEvent.click(screen.getByRole('button', { name: t('integrations.action.edit') }));
    expect(onEdit).toHaveBeenCalledWith(kind);
  });

  it.each(['wecom', 'future'])('uses the generic integration icon for %s', (kind) => {
    const onEdit = renderCard(kind as IntegrationKind);
    expect(screen.getByRole('article').querySelector('svg.integration-card-icon')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: t('integrations.action.edit') }));
    expect(onEdit).toHaveBeenCalledWith(kind);
  });

  it('keeps the webhook key out of the WeCom preview', () => {
    renderCard('wecom', { webhook_url: 'https://example.com/send?key=demo-value' });
    expect(screen.getByRole('article')).toHaveTextContent('key=********');
    expect(screen.getByRole('article')).not.toHaveTextContent('demo-value');
  });
});
