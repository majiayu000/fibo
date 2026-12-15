// Layout contract for the new-task screen (2026-11-18 real-device finding L69):
// ScrollView owns the flexible body with generous bottom clearance while the bottom Composer
// stays in a dedicated non-overlapping flex footer, so selecting a directory outside any
// space (which expands SpaceField with a warning and add-space button) never hides controls.
export const NEW_TASK_LAYOUT = {
  scroll: { flex: 1, minHeight: 0 } as const,
  scrollContent: { paddingHorizontal: 18, paddingTop: 8, gap: 16, paddingBottom: 32 } as const,
  footer: { flexShrink: 0, paddingTop: 8 } as const,
};
