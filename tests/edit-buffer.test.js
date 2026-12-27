import { expect, test } from "bun:test";
import { createEditBuffer } from "../frontend/modules/edit-buffer.js";

test("a late acknowledgement cannot sync a new editor at the same sequence", () => {
  const buffer = createEditBuffer(() => 0);
  buffer.markEdit(80, () => {});
  const old = buffer.captureToken(0);
  buffer.resetForTab();
  buffer.markEdit(80, () => {});
  buffer.cancelDebounce();
  buffer.acknowledge(old);
  expect(buffer.isTokenCurrent(old)).toBe(false);
  expect(buffer.hasPendingForTab(0)).toBe(true);
  buffer.acknowledge(buffer.captureToken(0));
  expect(buffer.hasAnyPending()).toBe(false);
});

test("only the last queued flush releases a tab after switching editors", async () => {
  let active = 0;
  const buffer = createEditBuffer(() => active);
  const first = Promise.withResolvers();
  const last = Promise.withResolvers();
  buffer.trackFlush(0, first.promise);
  buffer.trackFlush(0, last.promise);
  active = 1;
  buffer.resetForTab();
  first.resolve();
  await first.promise;
  expect(buffer.hasPendingForTab(0)).toBe(true);
  expect(buffer.hasPendingForTab(1)).toBe(false);
  expect(buffer.hasAnyPending()).toBe(true);
  last.reject(new Error("sync failed"));
  await expect(last.promise).rejects.toThrow("sync failed");
  expect(buffer.hasPendingForTab(0)).toBe(false);
  expect(buffer.hasAnyPending()).toBe(false);
});
