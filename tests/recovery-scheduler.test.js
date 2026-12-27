import { expect, test } from "bun:test";
import { createRecoveryScheduler } from "../frontend/modules/recovery-scheduler.js";

function setup(write, flush = () => true, hasPending) {
  const timers = new Set();
  const errors = [];
  const clock = {
    setTimeout(run, delay) {
      const timer = { run, delay };
      timers.add(timer);
      return timer;
    },
    clearTimeout(timer) { timers.delete(timer); },
  };
  const scheduler = createRecoveryScheduler({
    clock, write, flush, hasPending, needed: () => true, onError: err => errors.push(err),
  });
  function fire(delay) {
    const timer = [...timers].find(item => item.delay === delay);
    if (!timer) throw new Error(`No checkpoint due after ${delay} ms`);
    timers.delete(timer);
    return timer.run();
  }
  return { scheduler, timers, errors, fire };
}

test("a scheduled checkpoint owns both timers until writing, then returns to idle", async () => {
  const saved = Promise.withResolvers();
  const { scheduler, timers, fire } = setup(() => saved.promise);
  expect(scheduler.phase).toBe("idle");
  scheduler.schedule();
  expect(scheduler.phase).toBe("scheduled");
  const deadline = scheduler.deadline;
  scheduler.schedule();
  expect(scheduler.deadline).toBe(deadline);
  const writing = fire(30000);
  expect(scheduler.phase).toBe("writing");
  expect(timers.size).toBe(0);
  saved.resolve();
  await writing;
  expect(scheduler.phase).toBe("idle");
});

test("paused retry preserves the failure count and stops after three failed retries", async () => {
  let attempt = 0;
  const { scheduler, errors, timers, fire } = setup(() => {
    if (++attempt === 2) return { paused: true };
    throw new Error("disk full");
  });
  scheduler.schedule();
  for (const delay of [5000, 5000, 5000, 15000]) {
    await fire(delay);
    expect(scheduler.phase).toBe("retry_pending");
  }
  await fire(30000);
  expect(errors).toHaveLength(4);
  expect(scheduler.phase).toBe("idle");
  expect(timers.size).toBe(0);
});

test("new editing during backoff gets a fresh budget and invalidates the old retry", async () => {
  const { scheduler, fire, errors } = setup(() => { throw new Error("disk full"); });
  scheduler.schedule();
  await fire(5000);
  await fire(5000);
  const old = scheduler.timer;
  expect(old.delay).toBe(15000);
  scheduler.schedule();
  await old.run();
  expect(errors).toHaveLength(2);
  await fire(5000);
  expect(scheduler.timer.delay).toBe(5000);
});

test("edits due during a slow write run once after it, not concurrently", async () => {
  const saved = Promise.withResolvers();
  let writes = 0;
  const { scheduler, fire, timers } = setup(() => ++writes === 1 ? saved.promise : undefined);
  scheduler.schedule();
  const writing = fire(5000);
  await Promise.resolve();
  scheduler.schedule();
  await fire(5000);
  expect(writes).toBe(1);
  saved.resolve({ paused: true });
  await writing;
  expect(writes).toBe(2);
  expect(scheduler.phase).toBe("idle");
  expect(timers.size).toBe(0);
});

test("#106 an uncovered edit schedules one follow-up even without another input event", async () => {
  let pending = false;
  let writes = 0;
  const { scheduler, fire, timers } = setup(() => {
    pending = ++writes === 1;
  }, () => true, () => pending);
  scheduler.schedule();
  await fire(5000);
  expect(scheduler.phase).toBe("scheduled");
  await fire(5000);
  expect(writes).toBe(2);
  expect(scheduler.phase).toBe("idle");
  expect(timers.size).toBe(0);
});

test("close cancels a pending flush and failed close schedules a fresh checkpoint", async () => {
  const flushed = Promise.withResolvers();
  let writes = 0;
  const { scheduler, fire } = setup(() => { writes++; }, () => flushed.promise);
  scheduler.schedule();
  const writing = fire(5000);
  scheduler.cancel();
  scheduler.resumeAfterFailedClose();
  flushed.resolve(true);
  await writing;
  expect(writes).toBe(0);
  await fire(300);
  expect(writes).toBe(1);
});
