<script lang="ts">
  import { getServiceLifecycle } from "../lib/api";
  import { describeLifecycle, type LifecycleAction, type ServiceLifecycleExplanation } from "../lib/serviceLifecycle";

  interface Props {
    serviceId: string;
    revision: string;
    reloadDisabled: boolean;
    reloadService: () => Promise<void>;
    reviewSetting: (action: Exclude<LifecycleAction, "reload">) => void;
  }

  let { serviceId, revision, reloadDisabled, reloadService, reviewSetting }: Props = $props();
  let snapshot = $state<ServiceLifecycleExplanation | null>(null);
  let failed = $state(false);
  let reloading = $state(false);
  let refresh = $state(0);
  const current = $derived(snapshot ? describeLifecycle(snapshot.current) : null);
  const previous = $derived(snapshot?.lastBackground ? describeLifecycle(snapshot.lastBackground) : null);
  const refreshAvailable = $derived(failed || snapshot?.current === "waitingForInactivity"
    || snapshot?.current === "checkingSafety" || snapshot?.current === "checkingBadge"
    || snapshot?.current === "loadingPage" || snapshot?.current === "pendingRequests");

  $effect(() => {
    const id = serviceId;
    // Existing lifecycle and load events invalidate the selected service's
    // snapshot. Opening this panel never starts ongoing polling.
    void revision;
    void refresh;
    let currentRequest = true;
    void getServiceLifecycle(id).then((result) => {
      if (!currentRequest) return;
      snapshot = result;
      failed = false;
    }, () => {
      if (!currentRequest) return;
      snapshot = null;
      failed = true;
    });
    return () => { currentRequest = false; };
  });

  async function reload() {
    reloading = true;
    try {
      await reloadService();
    } finally {
      reloading = false;
      refresh += 1;
    }
  }
</script>

<div class="lifecycle-explanation">
  <div role="status" aria-atomic="true">
    {#if current}
      <strong>{current.title}</strong>
      <p>{current.detail}</p>
    {:else}
      <p>{failed ? "Unable to read the service’s background status." : "Reading background status…"}</p>
    {/if}
  </div>
  {#if previous}
    <div class="previous">
      <strong>Last background decision</strong>
      <p>{previous.title} · {previous.detail}</p>
    </div>
  {/if}
  {#if current?.action || refreshAvailable}
    <div class="actions">
      {#if current?.action}
        {@const action = current.action}
        {#if action.id === "reload"}
          <button type="button" disabled={reloadDisabled || reloading} onclick={reload}>{reloading ? "Reloading…" : action.label}</button>
        {:else}
          {@const id = action.id}
          <button type="button" onclick={() => reviewSetting(id)}>{action.label}</button>
        {/if}
      {/if}
      {#if refreshAvailable}
        <button type="button" onclick={() => (refresh += 1)}>Refresh status</button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .lifecycle-explanation { display: grid; gap: 9px; padding: 10px 12px; border: 1px solid var(--border); border-radius: 8px; }
  strong { color: var(--text); font-size: 13px; font-weight: 600; }
  p { color: var(--muted); font-size: 12px; line-height: 1.4; margin: 3px 0 0; }
  .previous { border-top: 1px solid var(--border); padding-top: 7px; }
  .actions { display: flex; flex-wrap: wrap; gap: 6px 12px; }
  button { background: transparent; padding: 3px 0; border: 0; color: var(--link); font-family: inherit; font-size: 12px; cursor: pointer; text-align: left; text-decoration: underline; }
  button:hover { color: var(--text); }
  button:focus-visible { outline: 2px solid var(--accent); outline-offset: 3px; border-radius: 2px; }
  button:disabled { color: var(--muted); cursor: default; }
</style>
