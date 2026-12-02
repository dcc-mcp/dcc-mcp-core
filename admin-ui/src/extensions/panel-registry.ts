import { useSyncExternalStore } from 'react';
import type { ReactNode } from 'react';
import type { Translator } from '../admin-types';

export interface PanelExtensionContext {
  activePanel: string;
  t: Translator;
}

export interface PanelExtensionDefinition {
  /** Unique panel identifier (must not collide with built-in panels). */
  id: string;
  /** Display label shown in navigation/tabs for external shells. */
  label: string;
  /** Logical navigation group name (e.g. `'extensions'`, `'pipeline'`). */
  group: string;
  /** Optional ascending sort weight. Defaults to `100`. */
  order?: number;
  /** Optional live badge value callback. */
  badge?: () => string | number | null;
  /** Render callback producing ReactNode (or framework-neutral view descriptor). */
  render: (context: PanelExtensionContext) => ReactNode | unknown;
}

/**
 * Runtime registry allowing external shells (`dcc-mcp-desktop`, studio plugins)
 * to register custom panels without modifying Admin UI core bundles.
 */
export class PanelExtensionRegistry {
  private readonly panels = new Map<string, PanelExtensionDefinition>();
  private readonly listeners = new Set<() => void>();
  private cachedSnapshot: PanelExtensionDefinition[] = [];

  private rebuildSnapshot() {
    this.cachedSnapshot = Array.from(this.panels.values()).sort((a, b) => {
      const orderDiff = (a.order ?? 100) - (b.order ?? 100);
      if (orderDiff !== 0) return orderDiff;
      return a.id.localeCompare(b.id);
    });
  }

  private emit() {
    for (const listener of this.listeners) {
      listener();
    }
  }

  register(definition: PanelExtensionDefinition): () => void {
    const id = definition.id.trim();
    if (!id) {
      throw new Error('Panel extension id must be a non-empty string');
    }
    this.panels.set(id, { ...definition, id });
    this.rebuildSnapshot();
    this.emit();
    return () => {
      this.unregister(id);
    };
  }

  unregister(id: string): boolean {
    const deleted = this.panels.delete(id.trim());
    if (deleted) {
      this.rebuildSnapshot();
      this.emit();
    }
    return deleted;
  }

  list(): readonly PanelExtensionDefinition[] {
    return this.cachedSnapshot;
  }

  subscribe(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }
}

export const globalPanelExtensionRegistry = new PanelExtensionRegistry();

declare global {
  var __DCC_MCP_ADMIN_EXTENSIONS__: PanelExtensionRegistry | undefined;
}

if (typeof globalThis !== 'undefined' && !globalThis.__DCC_MCP_ADMIN_EXTENSIONS__) {
  globalThis.__DCC_MCP_ADMIN_EXTENSIONS__ = globalPanelExtensionRegistry;
}

export function registerPanelExtension(definition: PanelExtensionDefinition): () => void {
  return globalPanelExtensionRegistry.register(definition);
}

export function unregisterPanelExtension(id: string): boolean {
  return globalPanelExtensionRegistry.unregister(id);
}

export function listPanelExtensions(): readonly PanelExtensionDefinition[] {
  return globalPanelExtensionRegistry.list();
}

export function subscribePanelExtensions(listener: () => void): () => void {
  return globalPanelExtensionRegistry.subscribe(listener);
}

export function usePanelExtensions(): readonly PanelExtensionDefinition[] {
  return useSyncExternalStore(
    subscribePanelExtensions,
    listPanelExtensions,
    listPanelExtensions,
  );
}
