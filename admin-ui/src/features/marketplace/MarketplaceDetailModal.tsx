import { ResolvedThemeContext } from '../../theme';
import { useContext, useState } from 'react';
import { DetailDialog } from '../../components/ui/detail-dialog';
import type { InterpolationValues, MessageKey } from '../../i18n';
import {
  marketplacePackageFormat,
  marketplacePackageSkills,
  type MarketplaceEntry,
} from '../../admin-types';
import { resolveDccIcon } from '../../platform';

type Translator = (key: MessageKey, values?: InterpolationValues) => string;

export type MarketplaceDetailModalProps = {
  entry: MarketplaceEntry | null;
  coreVersion?: string | null;
  installDcc?: string | null;
  onConfirmInstall?: () => void;
  onClose: () => void;
  t: Translator;
};

/// Portal-based modal showing full package details.
/// Shows description, version, tags, dcc, maintainer, url,
/// min_core_version, source, install type.
/// Displays a compatibility warning when min_core_version > current core version.
export function MarketplaceDetailModal({
  entry,
  coreVersion,
  installDcc,
  onConfirmInstall,
  onClose,
  t,
}: MarketplaceDetailModalProps) {
  const theme = useContext(ResolvedThemeContext);
  const [failedIcon, setFailedIcon] = useState<string | null>(null);
  const [failedShowcase, setFailedShowcase] = useState<string | null>(null);
  if (!entry) return null;

  const version = entry.version ?? t('marketplace.card.noVersion');
  const maintainer = entry.maintainer ?? undefined;
  const installType = entry.install?.type ?? null;
  const sourceLabel = entry.source_name ?? null;
  const sourceUrl = entry.source_url ?? null;
  const hasUrl = Boolean(entry.url);
  const dccIcon = entry.dcc.length === 1 ? resolveDccIcon(entry.dcc[0], theme) : null;
  const icon = entry.icon && entry.icon !== failedIcon ? entry.icon : dccIcon;
  const showcase = entry.showcase && entry.showcase !== failedShowcase ? entry.showcase : null;
  const requirements = [
    ...(entry.requires?.env ?? []).map((value) => `${value} · env`),
    ...(entry.requires?.bins ?? []).map((value) => `${value} · bin`),
    ...(entry.requires?.python ?? []).map((value) => `${value} · python`),
    ...(entry.requires?.skills ?? []).map((value) => `${value} · skill`),
  ];
  const packageSkills = marketplacePackageSkills(entry);
  const packageFormat = marketplacePackageFormat(entry);
  // Provenance comes from Core's project-owned trust rule, never from the
  // catalog's own maintainer/tag claims. Missing detail stays silently absent.
  const detail = entry.detail ?? null;
  const publisherLabel =
    detail?.publisher_kind === 'first_party'
      ? t('marketplace.detail.publisherFirstParty')
      : detail?.publisher_kind === 'third_party'
        ? t('marketplace.detail.publisherThirdParty')
        : detail?.publisher_kind === 'unknown'
          ? t('marketplace.detail.publisherUnknown')
          : null;
  const maturityLabel =
    detail?.maturity === 'experimental'
      ? t('marketplace.detail.maturityExperimental')
      : detail?.maturity === 'stable'
        ? t('marketplace.detail.maturityStable')
        : null;
  const releaseNotes = detail?.release_notes ?? null;

  // Compatibility check: warn if min_core_version > current core version
  const compatWarning =
    entry.min_core_version && coreVersion
      ? entry.min_core_version.localeCompare(coreVersion, undefined, { numeric: true }) > 0
      : false;

  return (
    <DetailDialog
      open
      onClose={onClose}
      title={entry.name}
      className="marketplace-detail-modal"
    >
      <button
        type="button"
        className="marketplace-detail-close"
        aria-label={t('marketplace.detail.close')}
        onClick={onClose}
      >
        &times;
      </button>

      {showcase ? (
        <div className="marketplace-detail-showcase">
          <img
            src={showcase}
            alt=""
            aria-hidden
            decoding="async"
            referrerPolicy="no-referrer"
            onError={() => setFailedShowcase(showcase)}
          />
        </div>
      ) : null}

      <div className="marketplace-detail-header">
        {icon ? (
          <img
            className="marketplace-detail-icon"
            src={icon}
            alt=""
            aria-hidden
            onError={() => { if (icon === entry.icon) setFailedIcon(icon); }}
          />
        ) : (
          <span className="marketplace-detail-icon-fallback">
            {entry.name.charAt(0).toUpperCase()}
          </span>
        )}
        <h2 className="marketplace-detail-name">{entry.name}</h2>
      </div>

      {compatWarning ? (
        <div className="marketplace-detail-warning" role="alert">
          {t('marketplace.detail.compatibilityWarning', {
            min: entry.min_core_version ?? '?',
            current: coreVersion ?? '?',
          })}
        </div>
      ) : null}

      <div className="marketplace-detail-grid">
        {entry.description ? (
          <div className="marketplace-detail-section marketplace-detail-desc">
            <h4>{t('marketplace.detail.description')}</h4>
            <p>{entry.description}</p>
          </div>
        ) : null}

        <div className="marketplace-detail-kv">
          <div className="marketplace-detail-kv-item">
            <span className="marketplace-detail-kv-label">{t('marketplace.detail.version')}</span>
            <span className="marketplace-detail-kv-value">{version}</span>
          </div>

          {entry.min_core_version ? (
            <div className="marketplace-detail-kv-item">
              <span className="marketplace-detail-kv-label">{t('marketplace.detail.minCoreVersion')}</span>
              <span className={`marketplace-detail-kv-value${compatWarning ? ' marketplace-detail-kv-warn' : ''}`}>
                {entry.min_core_version}
              </span>
            </div>
          ) : null}

          {maintainer ? (
            <div className="marketplace-detail-kv-item">
              <span className="marketplace-detail-kv-label">{t('marketplace.detail.maintainer')}</span>
              <span className="marketplace-detail-kv-value">{maintainer}</span>
            </div>
          ) : (
            <div className="marketplace-detail-kv-item">
              <span className="marketplace-detail-kv-label">{t('marketplace.detail.maintainer')}</span>
              <span className="marketplace-detail-kv-value muted">{t('marketplace.detail.noMaintainer')}</span>
            </div>
          )}

          {publisherLabel ? (
            <div className="marketplace-detail-kv-item">
              <span className="marketplace-detail-kv-label">{t('marketplace.detail.publisher')}</span>
              <span className="marketplace-detail-kv-value">{publisherLabel}</span>
            </div>
          ) : null}

          {maturityLabel ? (
            <div className="marketplace-detail-kv-item">
              <span className="marketplace-detail-kv-label">{t('marketplace.detail.maturity')}</span>
              <span className="marketplace-detail-kv-value">{maturityLabel}</span>
            </div>
          ) : null}

          {releaseNotes ? (
            <div className="marketplace-detail-kv-item">
              <span className="marketplace-detail-kv-label">{t('marketplace.detail.releaseNotes')}</span>
              <span className="marketplace-detail-kv-value">
                <a href={releaseNotes.url} target="_blank" rel="noreferrer noopener">
                  {t('marketplace.detail.releaseNotesFor', { version: releaseNotes.version })}
                </a>
                {' — '}
                {releaseNotes.summary}
              </span>
            </div>
          ) : null}

          {installType ? (
            <div className="marketplace-detail-kv-item">
              <span className="marketplace-detail-kv-label">{t('marketplace.detail.installType')}</span>
              <span className="marketplace-detail-kv-value marketplace-detail-mono">{installType}</span>
            </div>
          ) : null}

          {sourceLabel ? (
            <div className="marketplace-detail-kv-item">
              <span className="marketplace-detail-kv-label">{t('marketplace.detail.source')}</span>
              <span className="marketplace-detail-kv-value">
                {sourceUrl ? (
                  <a
                    href={sourceUrl}
                    target="_blank"
                    rel="noopener noreferrer"
                    className="marketplace-detail-link"
                  >
                    {sourceLabel}
                  </a>
                ) : (
                  sourceLabel
                )}
              </span>
            </div>
          ) : null}

          {hasUrl ? (
            <div className="marketplace-detail-kv-item">
              <span className="marketplace-detail-kv-label">{t('marketplace.detail.url')}</span>
              <span className="marketplace-detail-kv-value">
                <a
                  href={entry.url!}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="marketplace-detail-link"
                >
                  {t('marketplace.detail.visitProject')}
                </a>
              </span>
            </div>
          ) : null}
        </div>

        {entry.dcc.length > 0 ? (
          <div className="marketplace-detail-section">
            <h4>{t('marketplace.detail.dcc')}</h4>
            <div className="marketplace-detail-chip-row">
              {entry.dcc.map((dcc) => (
                <span key={dcc} className="marketplace-card-chip marketplace-card-chip-tag">
                  {dcc}
                </span>
              ))}
            </div>
          </div>
        ) : null}

        {entry.tags.length > 0 ? (
          <div className="marketplace-detail-section">
            <h4>{t('marketplace.detail.tags')}</h4>
            <div className="marketplace-detail-chip-row">
              {entry.tags.map((tag) => (
                <code key={tag} className="marketplace-card-chip marketplace-card-chip-tag">
                  {tag}
                </code>
              ))}
            </div>
          </div>
        ) : null}

        {packageSkills.length > 0 && packageFormat ? (
          <div className="marketplace-detail-section">
            <h4>
              {t('marketplace.detail.includedSkills')}
              {' · '}
              {t(
                packageFormat === 'agent-plugin'
                  ? 'marketplace.card.agentPlugin'
                  : 'marketplace.card.skillBundle',
                { count: packageSkills.length },
              )}
            </h4>
            <div className="marketplace-detail-chip-row">
              {packageSkills.map((skill) => (
                <code key={skill} className="marketplace-card-chip marketplace-card-chip-tag">
                  {skill}
                </code>
              ))}
            </div>
          </div>
        ) : null}

        {requirements.length > 0 ? (
          <div className="marketplace-detail-section">
            <h4>{t('marketplace.detail.requirements')}</h4>
            <p className="muted">{t('marketplace.detail.requirementsHint')}</p>
            <div className="marketplace-detail-chip-row">
              {requirements.map((requirement) => (
                <code key={requirement} className="marketplace-card-chip marketplace-card-chip-tag">
                  {requirement}
                </code>
              ))}
            </div>
          </div>
        ) : null}

        {installDcc && requirements.length > 0 && onConfirmInstall ? (
          <div className="marketplace-detail-install-confirm" role="alert">
            <p>{t('marketplace.install.requirementsNotice')}</p>
            <div className="marketplace-detail-install-actions">
              <button type="button" className="marketplace-detail-install-cancel" onClick={onClose}>
                {t('marketplace.install.cancel')}
              </button>
              <button type="button" className="marketplace-detail-install-continue" onClick={onConfirmInstall}>
                {t('marketplace.install.continue', { dcc: installDcc })}
              </button>
            </div>
          </div>
        ) : null}
      </div>
    </DetailDialog>
  );
}
