import { useContext, useState } from 'react';
import type { MarketplaceEntry } from '../../admin-types';
import { resolveHostIcon } from '../../platform';
import { ResolvedThemeContext } from '../../theme';

// "any" identifies a shared installation, not a particular host.
function isHost(dcc: string) {
  return dcc.trim() !== '' && dcc.toLowerCase() !== 'any';
}

export function MarketplaceHostIcon({ dcc }: { dcc: string }) {
  const theme = useContext(ResolvedThemeContext);
  if (!isHost(dcc)) return null;
  return <img className="marketplace-host-icon" src={resolveHostIcon(dcc, theme)} alt="" />;
}

type PackageIconProps = {
  entry: MarketplaceEntry;
  variant: 'card' | 'card-media' | 'detail';
};

export function MarketplacePackageIcon({ entry, variant }: PackageIconProps) {
  const resolved = useContext(ResolvedThemeContext);
  // The cover uses a dark backdrop in both themes.
  const theme = variant === 'card-media' ? 'dark' : resolved;
  const [failedIcon, setFailedIcon] = useState<string | null>(null);
  const className = `marketplace-${variant}-icon`;
  if (entry.icon && entry.icon !== failedIcon) {
    const icon = entry.icon;
    return (
      <img className={className} src={icon} alt="" referrerPolicy="no-referrer" onError={() => setFailedIcon(icon)} />
    );
  }

  const hosts = entry.dcc.filter(isHost);
  if (hosts.length === 0) {
    const fallback = variant === 'card-media' ? 'marketplace-card-media-monogram' : `${className}-fallback`;
    return <span className={fallback} aria-hidden>{entry.name.charAt(0).toUpperCase()}</span>;
  }
  if (hosts.length === 1) {
    return <img className={className} src={resolveHostIcon(hosts[0], theme)} alt="" />;
  }

  // Limit the preview to three marks. The full list stays available in the chips.
  return (
    <span className={`${className} marketplace-host-group`} aria-hidden>
      {hosts.slice(0, 3).map((dcc) => (
        <img key={dcc} src={resolveHostIcon(dcc, theme)} alt="" />
      ))}
    </span>
  );
}
