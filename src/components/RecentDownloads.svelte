<script lang="ts">
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { onMount } from "svelte";
  import { clearRecentDownloads, getRecentDownloads, revealRecentDownload, type RecentDownload } from "../lib/api";
  import { downloadRevealFailure, downloadRevealStatus } from "../lib/downloadReveal";

  let { onclose }: { onclose: () => void } = $props();

  let items = $state<RecentDownload[] | null>(null);
  let loadError = $state(false);
  let clearing = $state(false);
  let revealingId = $state<number | null>(null);
  let feedback = $state<{ text: string; error: boolean } | null>(null);
  let heading: HTMLHeadingElement;
  let active = false;
  let connecting = false;
  let unlisten: UnlistenFn | undefined;
  let request = 0;

  async function refresh() {
    const current = ++request;
    try {
      const snapshot = await getRecentDownloads();
      if (active && current === request) {
        items = snapshot;
        loadError = false;
      }
    } catch {
      if (active && current === request) loadError = true;
    }
  }

  async function load() {
    if (connecting) return;
    connecting = true;
    try {
      if (!unlisten) {
        // Subscribe first so a download arriving during the initial read is seen.
        const stop = await listen("recent-downloads-changed", () => { void refresh(); });
        if (!active) {
          stop();
          return;
        }
        unlisten = stop;
      }
      await refresh();
    } catch {
      if (active) loadError = true;
    } finally {
      connecting = false;
    }
  }

  async function reveal(item: RecentDownload) {
    if (clearing || revealingId !== null || !item.canShowInFolder) return;
    revealingId = item.id;
    feedback = null;
    try {
      const outcome = await revealRecentDownload(item.id);
      if (active) feedback = { text: downloadRevealStatus(outcome), error: false };
    } catch (error) {
      if (active) {
        feedback = {
          text: downloadRevealFailure(error, "This download is no longer in the list."),
          error: true,
        };
      }
    } finally {
      revealingId = null;
    }
  }

  async function clear() {
    if (clearing || revealingId !== null || !items?.length) return;
    clearing = true;
    feedback = null;
    try {
      await clearRecentDownloads();
      if (!active) return;
      items = [];
      await refresh();
      if (active) {
        feedback = { text: "Recent downloads cleared.", error: false };
        heading.focus();
      }
    } catch {
      if (active) feedback = { text: "Unable to clear recent downloads. Try again.", error: true };
    } finally {
      clearing = false;
    }
  }

  onMount(() => {
    active = true;
    heading.focus();
    void load();
    return () => {
      active = false;
      unlisten?.();
    };
  });
</script>

<section aria-labelledby="recent-downloads-title" aria-busy={(items === null && !loadError) || clearing}>
  <header>
    <div>
      <h2 id="recent-downloads-title" tabindex="-1" bind:this={heading}>Recent downloads</h2>
      <p>Downloads are listed for this session only.</p>
    </div>
    <button class="close" type="button" aria-label="Close recent downloads" title="Close recent downloads" onclick={onclose}>✕</button>
  </header>

  {#if loadError}
    <p class="failure" role="status">Unable to load recent downloads.</p>
    <button type="button" onclick={load}>Try again</button>
  {:else if items === null}
    <p role="status">Loading recent downloads…</p>
  {:else if items.length === 0}
    <p class="empty">No recent downloads.</p>
  {/if}

  {#if items?.length}
    <div class="toolbar">
      <button type="button" disabled={clearing || revealingId !== null} onclick={clear}>Clear list</button>
    </div>
    <ol aria-label="Completed downloads">
      {#each items as item (item.id)}
        <li>
          <bdi>{item.filename}</bdi>
          {#if item.canShowInFolder}
            <button type="button" aria-label={"Show in folder: " + item.filename}
              disabled={clearing || revealingId !== null} onclick={() => reveal(item)}>
              {revealingId === item.id ? "Showing…" : "Show in folder"}
            </button>
          {:else}
            <span class="unavailable">Saved location unavailable</span>
          {/if}
        </li>
      {/each}
    </ol>
  {/if}

  <div role="status" aria-atomic="true">
    {#if feedback}<p class:failure={feedback.error}>{feedback.text}</p>{/if}
  </div>
</section>

<style>
  section { min-width: 0; }
  header { display: flex; justify-content: space-between; align-items: flex-start; gap: 12px; }
  h2 { margin: 0; font-size: 18px; }
  p { color: var(--muted); line-height: 1.4; margin: 6px 0 0; }
  .empty { margin-top: 20px; }
  .toolbar { display: flex; justify-content: flex-end; margin-top: 16px; }
  ol { margin: 8px 0 12px; padding: 0; list-style: none; }
  li { display: flex; align-items: center; flex-wrap: wrap; gap: 8px 12px; padding: 10px 0; border-top: 1px solid var(--border2); }
  bdi { flex: 1 1 140px; min-width: 0; overflow-wrap: anywhere; user-select: text; }
  button { padding: 6px 10px; border: 1px solid var(--border2); border-radius: 8px; background: var(--input); color: var(--text2); font-family: inherit; font-size: inherit; font-weight: 600; cursor: pointer; }
  button:enabled:hover { background: var(--hover); border-color: var(--accent); }
  button:disabled { opacity: 0.55; cursor: default; }
  button:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
  .unavailable { color: var(--muted); font-size: 12px; }
  .failure { color: var(--danger, var(--text2)); }
</style>
