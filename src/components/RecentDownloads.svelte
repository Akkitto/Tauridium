<script lang="ts">
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { onMount } from "svelte";
  import {
    clearRecentDownloads, getRecentDownloads, revealRecentDownload, setRecentDownloadRetention,
    type RecentDownload, type RecentDownloadsSnapshot,
  } from "../lib/api";
  import { downloadRevealFailure, downloadRevealStatus } from "../lib/downloadReveal";

  let { onclose }: { onclose: () => void } = $props();

  let snapshot = $state<RecentDownloadsSnapshot | null>(null);
  const items = $derived(snapshot?.items ?? []);
  const currentItems = $derived(items.filter((item) => !item.earlierSession));
  const earlierItems = $derived(items.filter((item) => item.earlierSession));
  let savingRetention = $state(false);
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
      const result = await getRecentDownloads();
      if (active && current === request) {
        snapshot = result;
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
    if (clearing || savingRetention || revealingId !== null || !item.canShowInFolder) return;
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
    if (clearing || savingRetention || revealingId !== null || (!items.length && !snapshot?.storageProblem)) return;
    clearing = true;
    feedback = null;
    try {
      await clearRecentDownloads();
      if (!active) return;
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

  async function changeRetention(keep: boolean) {
    if (!snapshot?.retentionAvailable || savingRetention || clearing || revealingId !== null) return;
    savingRetention = true;
    feedback = null;
    try {
      const result = await setRecentDownloadRetention(keep);
      if (!active) return;
      snapshot = result;
      await refresh();
      if (active) {
        feedback = {
          text: keep ? "Recent downloads will be kept between sessions." : "Earlier downloads cleared. New history is session-only.",
          error: false,
        };
      }
    } catch {
      if (active) feedback = { text: "Unable to update download retention. Try again.", error: true };
    } finally {
      savingRetention = false;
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

{#snippet rows(entries: RecentDownload[], label: string)}
  <ol aria-label={label}>
    {#each entries as item (item.id)}
      <li>
        <bdi>{item.filename}</bdi>
        {#if item.canShowInFolder}
          <button type="button" aria-label={"Show in folder: " + item.filename}
            disabled={clearing || savingRetention || revealingId !== null} onclick={() => reveal(item)}>
            {revealingId === item.id ? "Showing…" : "Show in folder"}
          </button>
        {:else}
          <span class="unavailable">Saved location unavailable</span>
        {/if}
      </li>
    {/each}
  </ol>
{/snippet}

<section aria-labelledby="recent-downloads-title" aria-busy={(snapshot === null && !loadError) || clearing || savingRetention}>
  <header>
    <h2 id="recent-downloads-title" tabindex="-1" bind:this={heading}>Recent downloads</h2>
    <button class="close" type="button" aria-label="Close recent downloads" title="Close recent downloads" onclick={onclose}>✕</button>
  </header>

  {#if loadError}
    <p class="failure" role="status">Unable to load recent downloads.</p>
    <button type="button" onclick={load}>Try again</button>
  {/if}

  {#if snapshot === null}
    {#if !loadError}<p role="status">Loading recent downloads…</p>{/if}
  {:else}
    <div class="toolbar">
      {#if snapshot.retentionAvailable}
        <div>
          <label class="retention">
            <input type="checkbox" checked={snapshot.keepBetweenSessions}
              disabled={clearing || savingRetention || revealingId !== null}
              aria-describedby="recent-downloads-retention-help"
              onchange={(event) => {
                const keep = event.currentTarget.checked;
                event.currentTarget.checked = snapshot?.keepBetweenSessions ?? false;
                void changeRetention(keep);
              }} />
            Keep recent downloads between sessions
          </label>
          <p id="recent-downloads-retention-help" class="retention-help">
            {snapshot.keepBetweenSessions
              ? "Save up to 30 filenames and their locations for this profile on this device. Turning this off clears earlier entries."
              : "Session-only. Turn this on to save recent filenames and their locations on this device."}
          </p>
        </div>
      {:else}
        <p>Downloads are listed for this session only.</p>
      {/if}
      {#if items.length || snapshot.storageProblem}
        <button type="button" disabled={clearing || savingRetention || revealingId !== null} onclick={clear}>Clear list</button>
      {/if}
    </div>

    {#if snapshot.storageProblem}
      <p class="failure" role="status">Saved download history is unavailable or could not be updated.</p>
    {/if}

    {#if !items.length}
      <p class="empty">No recent downloads.</p>
    {:else if !currentItems.length}
      <p class="empty">No downloads this session.</p>
    {:else}
      {#if earlierItems.length}<h3>This session</h3>{/if}
      {@render rows(currentItems, "Downloads this session")}
    {/if}

    {#if earlierItems.length}
      <details>
        <summary>Earlier sessions ({earlierItems.length})</summary>
        {@render rows(earlierItems, "Downloads from earlier sessions")}
      </details>
    {/if}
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
  .toolbar { display: flex; justify-content: space-between; align-items: flex-start; flex-wrap: wrap; gap: 8px 16px; margin-top: 16px; }
  .toolbar > button { margin-left: auto; }
  .retention { display: flex; align-items: flex-start; gap: 8px; color: var(--text2); cursor: pointer; }
  .retention input { accent-color: var(--accent); margin: 3px 0 0; font-family: inherit; }
  .retention-help { font-size: 12px; margin: 4px 0 0 22px; }
  h3 { margin: 18px 0 0; color: var(--text2); font-size: 14px; }
  details { margin-top: 12px; border-top: 1px solid var(--border2); }
  summary { padding: 10px 0; color: var(--text2); font-size: 14px; font-weight: 600; cursor: pointer; }
  details ol { margin-top: 0; }
  details li { padding: 6px 0; }
  details li button { padding: 4px 8px; font-size: 12px; }
  summary:focus-visible, .retention input:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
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
