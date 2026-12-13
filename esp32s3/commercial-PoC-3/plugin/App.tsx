import { mount, signal, Text, View } from "nsh";

export type EntitlementState =
  | { kind: "none" }
  | { kind: "official_hardware"; mac: string }
  | { kind: "paid_token"; licenseId: string };

export function evaluateCaptureAction(entitlement: EntitlementState): {
  allowed: boolean;
  action: string;
  message: string;
} {
  if (entitlement.kind === "none") {
    return {
      allowed: false,
      action: "BLOCKED_UPGRADE_REQUIRED",
      message: "Locked: requires Official StadiaWave Adapter or Paid License (builderclub.io/store)",
    };
  }
  if (entitlement.kind === "official_hardware") {
    return {
      allowed: true,
      action: "OBS_TRIGGER_REPLAY_BUFFER",
      message: `Unlocked via Official Hardware (${entitlement.mac}): Replay Buffer saved!`,
    };
  }
  return {
    allowed: true,
    action: "OBS_TRIGGER_REPLAY_BUFFER",
    message: `Unlocked via Paid License (${entitlement.licenseId}): Replay Buffer saved!`,
  };
}

function App() {
  const entitlement = signal<EntitlementState>({ kind: "none" });
  const statusText = signal("Waiting for Capture key...");

  const onCapturePress = () => {
    const res = evaluateCaptureAction(entitlement());
    statusText.set(res.message);
  };

  return (
    <View class="flex-1 pt-[env(safe-area-inset-top)] pr-[env(safe-area-inset-right)] pb-[env(safe-area-inset-bottom)] pl-[env(safe-area-inset-left)] items-center justify-center gap-4 bg-background p-6">
      <Text class="text-2xl font-semibold text-foreground">OBS Deck Pro (PoC-3)</Text>
      <Text class="text-sm text-muted-foreground">{statusText()}</Text>
      <View class="flex-row gap-3">
        <View
          onPress={() => entitlement.set({ kind: "official_hardware", mac: "84:c7:bb:57:c1:74" })}
          role="button"
          class="rounded-(--radius) bg-secondary px-4 py-2"
        >
          <Text class="text-sm text-secondary-foreground">Simulate Official HW</Text>
        </View>
        <View
          onPress={onCapturePress}
          role="button"
          class="rounded-(--radius) bg-primary px-5 py-2 active:bg-primary/90"
        >
          <Text class="text-sm text-primary-foreground">Simulate Capture Key</Text>
        </View>
      </View>
    </View>
  );
}

mount(App);
