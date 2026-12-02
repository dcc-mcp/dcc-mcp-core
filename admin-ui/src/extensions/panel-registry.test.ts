import { describe, expect, it, vi } from 'vitest';
import { PanelExtensionRegistry } from './panel-registry';

describe('PanelExtensionRegistry', () => {
  it('registers, sorts deterministically by order and id, overwrites, and notifies subscribers', () => {
    const registry = new PanelExtensionRegistry();
    const listener = vi.fn();
    const unsub = registry.subscribe(listener);

    const disposeA = registry.register({
      id: 'renderfarm-queue',
      label: 'Render Farm',
      group: 'pipeline',
      order: 20,
      render: () => 'renderfarm',
    });
    registry.register({
      id: 'maya-scene-audit',
      label: 'Maya Audit',
      group: 'dcc',
      order: 10,
      render: () => 'maya-audit',
    });
    registry.register({
      id: 'blender-shaders',
      label: 'Blender Shaders',
      group: 'dcc',
      order: 10,
      render: () => 'blender-shaders',
    });

    expect(registry.list().map((p) => p.id)).toEqual([
      'blender-shaders',
      'maya-scene-audit',
      'renderfarm-queue',
    ]);
    expect(listener).toHaveBeenCalledTimes(3);

    // Overwriting an existing id replaces it cleanly without duplicating.
    registry.register({
      id: 'maya-scene-audit',
      label: 'Maya Scene Audit v2',
      group: 'dcc',
      order: 5,
      render: () => 'maya-audit-v2',
    });
    expect(registry.list().map((p) => p.id)).toEqual([
      'maya-scene-audit',
      'blender-shaders',
      'renderfarm-queue',
    ]);
    expect(registry.list()[0].label).toBe('Maya Scene Audit v2');

    // Dispose helper unregisters cleanly.
    disposeA();
    expect(registry.list().map((p) => p.id)).toEqual([
      'maya-scene-audit',
      'blender-shaders',
    ]);
    expect(registry.unregister('does-not-exist')).toBe(false);

    unsub();
  });
});
