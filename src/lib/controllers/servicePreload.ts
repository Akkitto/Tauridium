export type PreloadOutcome = "complete" | "deferred";

const INITIAL_DELAY = 1500;
const BETWEEN_SERVICES = 700;

export class ServicePreloadQueue {
  private ids: string[] = [];
  private index = 0;
  private generation = 0;
  private exposureRevision = 0;
  private exposed = false;
  private running = false;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private delay = INITIAL_DELAY;

  constructor(
    private readonly preload: (id: string) => Promise<PreloadOutcome> | undefined,
    private readonly onError: (error: unknown) => void,
  ) {}

  replace(ids: string[]) {
    this.clearTimer();
    this.ids = ids;
    this.index = 0;
    this.delay = INITIAL_DELAY;
    this.generation++;
    this.schedule();
  }

  setExposed(exposed: boolean) {
    this.exposureRevision++;
    this.exposed = exposed;
    if (!exposed) this.clearTimer();
    else this.schedule();
  }

  private clearTimer() {
    if (this.timer === undefined) return;
    clearTimeout(this.timer);
    this.timer = undefined;
  }

  private schedule() {
    if (this.timer !== undefined || !this.exposed || this.running || this.index === this.ids.length) return;
    this.timer = setTimeout(() => void this.step(), this.delay);
  }

  private async step() {
    this.timer = undefined;
    if (!this.exposed) return;
    const generation = this.generation;
    const revision = this.exposureRevision;
    let work: Promise<PreloadOutcome> | undefined;
    while (this.index < this.ids.length && !work) {
      work = this.preload(this.ids[this.index]);
      if (!work) this.index++;
    }
    if (!work) return;

    this.running = true;
    let outcome: PreloadOutcome = "complete";
    try {
      outcome = await work;
    } catch (error) {
      this.onError(error);
    } finally {
      this.running = false;
    }
    if (generation === this.generation) {
      this.delay = BETWEEN_SERVICES;
      if (outcome === "deferred") {
        // A native hide during dispatch keeps this ID at the front. Respect a
        // newer reveal that may already have arrived while the request settled.
        if (revision === this.exposureRevision) this.exposed = false;
      } else {
        this.index++;
      }
    }
    this.schedule();
  }
}
