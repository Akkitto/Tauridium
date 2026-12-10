<script lang="ts">
  import type { QuickSwitcherMode } from "../lib/navigation";
  import type { QuickSwitcherItem } from "../lib/quickSwitcher";

  interface Props {
    activeId: string | null;
    activeWorkspace: string | null;
    chooseQuickSwitcherItem: (item: QuickSwitcherItem) => void;
    closeQuickSwitcher: (restore?: boolean) => void;
    quickSwitcherIndex: number;
    quickSwitcherItems: QuickSwitcherItem[];
    quickSearchAllWorkspaces: boolean;
    quickSwitcherMode: QuickSwitcherMode | null;
    quickSwitcherQuery: string;
  }

  let {
    activeId,
    activeWorkspace,
    chooseQuickSwitcherItem,
    closeQuickSwitcher,
    quickSwitcherIndex = $bindable(),
    quickSearchAllWorkspaces = $bindable(),
    quickSwitcherItems,
    quickSwitcherMode,
    quickSwitcherQuery = $bindable(),
  }: Props = $props();

  let panel = $state<HTMLDivElement>();
  let list = $state<HTMLDivElement>();
  const rows = $derived(quickSwitcherItems.slice(0, 100));
  const selectedIndex = $derived(Math.min(quickSwitcherIndex, rows.length - 1));

  function isCurrent(item: QuickSwitcherItem): boolean {
    return item.kind === "service"
      ? item.id === activeId && item.workspaceId === activeWorkspace
      : item.id === (activeWorkspace ?? "__all__");
  }

  function resultKey(item: QuickSwitcherItem): string {
    return JSON.stringify([item.kind, item.id, item.kind === "service" ? item.workspaceId : null]);
  }

  function keepTabInSwitcher(event: KeyboardEvent) {
    if (!quickSwitcherMode || event.key !== "Tab" || !panel?.contains(document.activeElement)) return;
    const controls = panel.querySelectorAll<HTMLElement>(".quick-switcher-head input, .quick-switcher-head button");
    const first = controls[0];
    const last = controls[controls.length - 1];
    if (event.shiftKey ? document.activeElement === first : document.activeElement === last) {
      event.preventDefault();
      (event.shiftKey ? last : first)?.focus();
    }
  }

  $effect(() => {
    if (selectedIndex >= 0) list?.children[selectedIndex]?.scrollIntoView({ block: "nearest" });
  });
</script>

<svelte:window onkeydown={keepTabInSwitcher} />

{#if quickSwitcherMode}
  <div class="quick-switcher-backdrop" role="presentation" onclick={(event) => event.currentTarget === event.target && closeQuickSwitcher()}>
    <div class="quick-switcher" role="dialog" aria-modal="true" bind:this={panel} aria-label={quickSwitcherMode === "service" ? "Quick service search" : "Quick workspace switcher"}>
      <div class="quick-switcher-head">
        <input
          type="search"
          role="combobox"
          aria-autocomplete="list"
          aria-expanded="true"
          aria-controls="quick-switcher-results"
          aria-activedescendant={selectedIndex >= 0 ? "quick-switcher-result-" + selectedIndex : undefined}
          value={quickSwitcherQuery}
          placeholder={quickSwitcherMode === "service" ? "Search services…" : "Search workspaces…"}
          aria-label={quickSwitcherMode === "service" ? "Search services" : "Search workspaces"}
          oninput={(event) => { quickSwitcherQuery = event.currentTarget.value; quickSwitcherIndex = 0; }}
        />
        {#if quickSwitcherMode === "service" && activeWorkspace !== null}
          <label class="quick-switcher-scope">
            <input type="checkbox" checked={quickSearchAllWorkspaces}
              onchange={(event) => {
                quickSearchAllWorkspaces = event.currentTarget.checked;
                quickSwitcherIndex = 0;
              }} />
            Search all workspaces
          </label>
        {/if}
        <button class="icon-button" type="button" aria-label="Close quick switcher" title="Close" onclick={() => closeQuickSwitcher()}>×</button>
      </div>
      <div class="quick-switcher-results" id="quick-switcher-results" bind:this={list} role="listbox" aria-label="Quick switcher results">
        {#each rows as item, index (resultKey(item))}
          <button
            class="quick-switcher-item"
            class:active={index === selectedIndex}
            class:current={isCurrent(item)}
            type="button"
            id={"quick-switcher-result-" + index}
            tabindex="-1"
            role="option"
            aria-selected={index === selectedIndex}
            aria-current={isCurrent(item) ? "true" : undefined}
            onmouseenter={() => (quickSwitcherIndex = index)}
            onclick={() => chooseQuickSwitcherItem(item)}
          >
            <span>{item.label}</span>
            <small>{item.kind === "service" ? item.workspaceLabel ?? "Service" : "Workspace"}</small>
          </button>
        {:else}
          <div class="quick-switcher-empty">No matches</div>
        {/each}
      </div>
      {#if quickSwitcherItems.length > 100}<p class="quick-switcher-hint">Showing the first 100 matches. Refine your search to narrow the list.</p>{/if}
    </div>
  </div>
{/if}

<style>

  button, input { font-family: inherit; }
  input[type="search"] {
    padding: 9px 11px; border-radius: 8px; border: 1px solid var(--border2);
    background: var(--input); color: var(--text); font-size: 14px;
  }
  .icon-button {
    width: 34px; height: 34px; display: inline-grid; place-items: center; flex: none;
    border: 1px solid transparent; border-radius: 8px; background: transparent; color: var(--muted);
    cursor: pointer; font-size: 15px; line-height: 1;
  }
  .icon-button:hover { background: var(--hover); color: var(--text); border-color: var(--border); }
  .icon-button:focus-visible {
    outline: 2px solid var(--accent); outline-offset: 2px;
  }
  .quick-switcher-backdrop { position: fixed; inset: 0; z-index: 1000; display: flex; justify-content: center; align-items: flex-start; padding-top: min(14vh, 120px); background: rgba(0, 0, 0, 0.46); }
  .quick-switcher { width: min(620px, calc(100vw - 32px)); max-height: min(68vh, 680px); overflow: hidden; display: flex; flex-direction: column; border: 1px solid var(--border2); border-radius: 12px; background: var(--panel); box-shadow: 0 18px 60px rgba(0, 0, 0, 0.48); }
  .quick-switcher-head { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 8px; padding: 10px; border-bottom: 1px solid var(--border); }
  .quick-switcher-head input[type="search"] { grid-row: 1; grid-column: 1; width: 100%; box-sizing: border-box; min-height: 38px; }
  .quick-switcher-head .icon-button { grid-row: 1; grid-column: 2; }
  .quick-switcher-scope { grid-column: 1 / -1; display: flex; align-items: center; gap: 7px; color: var(--text2); font-size: 13px; cursor: pointer; }
  .quick-switcher-scope input { accent-color: var(--accent); margin: 0; }
  .quick-switcher-scope input:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
  .quick-switcher-results { min-height: 48px; overflow-y: auto; overscroll-behavior: contain; padding: 6px; }
  .quick-switcher-item { width: 100%; min-height: 40px; display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 8px 10px; border: 1px solid transparent; border-radius: 8px; background: transparent; color: var(--text2); cursor: pointer; text-align: left; font: inherit; }
  .quick-switcher-item:hover, .quick-switcher-item.active { background: var(--hover); border-color: var(--border); }
  .quick-switcher-item span, .quick-switcher-item small { min-width: 0; overflow-wrap: anywhere; }
  .quick-switcher-item small { max-width: 45%; text-align: right; color: var(--muted); font-size: 12px; }
  .quick-switcher-item.current { background: var(--accent); border-color: var(--accent); color: var(--accent-fg); }
  .quick-switcher-item.current small { color: var(--accent-fg); opacity: 0.78; }
  .quick-switcher-empty, .quick-switcher-hint { padding: 16px; color: var(--muted); font-size: 12px; text-align: center; }
  .quick-switcher-hint { margin: 0; padding: 8px 12px; border-top: 1px solid var(--border); }

</style>
