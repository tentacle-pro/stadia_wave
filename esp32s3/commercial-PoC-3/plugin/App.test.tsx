import { expect, open, test } from "nsh/test";

test("blocks capture without entitlement and allows with official hardware", async () => {
  const app = await open("./App.tsx");
  expect(app.texts()).toContain("Waiting for Capture key...");
  await app.press("Simulate Capture Key");
  expect(app.texts()).toContain(
    "Locked: requires Official StadiaWave Adapter or Paid License (builderclub.io/store)"
  );
  await app.press("Simulate Official HW");
  await app.press("Simulate Capture Key");
  expect(app.texts()).toContain(
    "Unlocked via Official Hardware (84:c7:bb:57:c1:74): Replay Buffer saved!"
  );
});
