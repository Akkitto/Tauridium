import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ServicePreloadQueue, type PreloadOutcome } from "./servicePreload";

describe("ServicePreloadQueue", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("keeps hidden startup and an interrupted queue dormant until reveal", async () => {
    const preload = vi.fn().mockResolvedValue("complete");
    const queue = new ServicePreloadQueue(preload, vi.fn());
    queue.replace(["mail", "chat"]);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(preload).not.toHaveBeenCalled();
    expect(vi.getTimerCount()).toBe(0);

    queue.setExposed(true);
    await vi.advanceTimersByTimeAsync(1500);
    expect(preload.mock.calls).toEqual([["mail"]]);
    queue.setExposed(false);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(preload.mock.calls).toEqual([["mail"]]);
    expect(vi.getTimerCount()).toBe(0);

    queue.setExposed(true);
    await vi.advanceTimersByTimeAsync(700);
    expect(preload.mock.calls).toEqual([["mail"], ["chat"]]);
  });

  it("retains the deferred service when native visibility wins the dispatch race", async () => {
    const preload = vi.fn().mockResolvedValueOnce("deferred").mockResolvedValue("complete");
    const queue = new ServicePreloadQueue(preload, vi.fn());
    queue.setExposed(true);
    queue.replace(["mail", "chat"]);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(preload.mock.calls).toEqual([["mail"]]);
    expect(vi.getTimerCount()).toBe(0);

    queue.setExposed(true);
    await vi.advanceTimersByTimeAsync(1400);
    expect(preload.mock.calls).toEqual([["mail"], ["mail"], ["chat"]]);
  });

  it("accepts a reveal signal that overtakes the response to a deferred preload", async () => {
    let settle!: (outcome: PreloadOutcome) => void;
    const pending = new Promise<PreloadOutcome>((resolve) => { settle = resolve; });
    const preload = vi.fn().mockReturnValueOnce(pending).mockResolvedValue("complete");
    const queue = new ServicePreloadQueue(preload, vi.fn());
    queue.setExposed(true);
    queue.replace(["mail"]);
    await vi.advanceTimersByTimeAsync(1500);
    queue.setExposed(false);
    queue.setExposed(true);
    settle("deferred");
    await vi.advanceTimersByTimeAsync(700);
    expect(preload.mock.calls).toEqual([["mail"], ["mail"]]);
  });

  it("discards an old plan without overlapping work and skips ineligible IDs immediately", async () => {
    let settle!: (outcome: PreloadOutcome) => void;
    const pending = new Promise<PreloadOutcome>((resolve) => { settle = resolve; });
    const preload = vi.fn((id: string) => {
      if (id === "old") return pending;
      if (id === "disabled") return undefined;
      return Promise.resolve<PreloadOutcome>("complete");
    });
    const queue = new ServicePreloadQueue(preload, vi.fn());
    queue.setExposed(true);
    queue.replace(["old", "stale"]);
    await vi.advanceTimersByTimeAsync(1500);
    queue.replace([]);
    queue.replace(["disabled", "new"]);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(preload.mock.calls).toEqual([["old"]]);

    settle("deferred");
    await vi.advanceTimersByTimeAsync(1500);
    expect(preload.mock.calls).toEqual([["old"], ["disabled"], ["new"]]);
    expect(vi.getTimerCount()).toBe(0);
  });
});
