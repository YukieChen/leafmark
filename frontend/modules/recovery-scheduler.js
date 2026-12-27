const RETRIES = [5000, 15000, 30000];
const DEBOUNCE = 5000;
const MAX_WAIT = 30000;

// Only one checkpoint may run. Edits during a write own the next deadline
// and retry budget, even if the old write subsequently fails.
export function createRecoveryScheduler({
  needed, hasPending, flush, write, onSuccess, onError, clock = globalThis,
}) {
  let job = { phase: "idle" };

  function clear(pending) {
    clock.clearTimeout(pending.timer);
    clock.clearTimeout(pending.deadline);
  }

  function cancel() {
    clear(job.next ?? job);
    job = { phase: "idle" };
  }

  function arm(pending, delay) {
    clock.clearTimeout(pending.timer);
    const timer = clock.setTimeout(() => {
      if (pending.timer === timer) return checkpoint(pending);
    }, delay);
    pending.timer = timer;
  }

  function schedule(delay = DEBOUNCE) {
    const writing = job.phase === "writing";
    const pending = (writing ? job.next : job) ?? {};
    pending.phase = "scheduled";
    pending.failures = 0;
    if (writing) job.next = pending;
    if (!needed()) {
      clock.clearTimeout(pending.deadline);
      pending.deadline = null;
    } else if (pending.deadline == null) {
      pending.deadline = clock.setTimeout(() => checkpoint(pending), MAX_WAIT);
    }
    arm(pending, delay);
  }

  async function checkpoint(pending) {
    if (job.next === pending) {
      pending.ready = true;
      return;
    }
    if (job !== pending) return;
    clear(pending);
    const writing = { phase: "writing", next: null };
    job = writing;
    let failed = false;
    let paused = false;
    try {
      const flushed = await flush();
      if (job !== writing) return;
      failed = !flushed;
      if (flushed) {
        const result = await write();
        if (job !== writing) return;
        paused = result?.paused;
        if (!paused) onSuccess?.(result);
      }
    } catch (err) {
      if (job !== writing) return;
      onError(err);
      failed = true;
    }
    if (job !== writing) return;
    if (writing.next) {
      job = writing.next;
      if (job.ready) return checkpoint(job);
    } else if (paused || (failed && needed() && pending.failures < RETRIES.length)) {
      const failures = pending.failures;
      job = { phase: "retry_pending", failures: paused ? failures : failures + 1 };
      arm(job, paused ? DEBOUNCE : RETRIES[failures]);
    } else {
      job = { phase: "idle" };
      if (!failed && hasPending?.()) schedule();
    }
  }

  return {
    schedule, cancel,
    resumeAfterFailedClose() { if (needed()) schedule(300); },
    get phase() { return job.phase; },
    get timer() { return (job.next ?? job).timer ?? null; },
    get deadline() { return (job.next ?? job).deadline ?? null; },
  };
}
