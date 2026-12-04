(function(){
  function createFerdium(){
    const loops = [];
    const watches = [];
    let foreground = false;
    let interval = 0;
    function run(callback) {
      try { callback(); } catch (_) {}
    }

    function disconnect(watch) {
      watch.observer?.disconnect();
      watch.observer = null;
    }

    function stopObservers(event) {
      if (event?.type === 'pagehide' && !event.persisted) {
        watches.forEach(disconnect);
        watches.length = 0;
        loops.length = 0;
        return;
      }
      for (const watch of watches) {
        disconnect(watch);
        watch.dirty = true;
      }
      foreground = false;
    }

    function observe(watch) {
      if (!watch.target || typeof MutationObserver !== 'function') return;
      try {
        const target = watch.target();
        if (Array.isArray(target) && target.length > 4) return;
        const elements = (Array.isArray(target) ? target : [target]).filter(Boolean);
        if (!elements.length || elements.some(element =>
          element.nodeType !== 1 || element.ownerDocument !== document ||
          !element.isConnected || [document.body, document.documentElement, document.head].includes(element))) {
          return;
        }
        const observer = new MutationObserver(() => {
          watch.dirty = true;
          // One signal is enough until the next host round.
          disconnect(watch);
        });
        const options = { childList: true, characterData: true, subtree: true };
        if (watch.attributes.length) options.attributeFilter = watch.attributes;
        watch.observer = observer;
        for (const element of elements) observer.observe(element, options);
        watch.nodes = elements;
      } catch (_) {
        disconnect(watch);
      }
    }

    function runWatch(watch, refreshed, promptDelivery, maxRounds) {
      if (watch.observer?.takeRecords().length) watch.dirty = true;
      const lostTarget = watch.nodes.some(node => !node.isConnected);
      if (!watch.dirty && !refreshed && !lostTarget &&
          !(promptDelivery && !watch.observer) && --watch.remaining > 0) return;

      disconnect(watch);
      watch.nodes = [];
      watch.dirty = false;
      // Observe before running so synchronous DOM writes are also accounted for.
      observe(watch);
      const before = window.__pakeBadgeKey();
      run(watch.callback);
      const changed = before !== window.__pakeBadgeKey();
      watch.quiet = changed || refreshed || lostTarget ? 0 : Math.min(2, watch.quiet + 1);
      // A connected scope still gets a periodic compatibility check. With
      // polling alone, foreground and delivery-dependent callbacks stay prompt.
      watch.remaining = Math.min(maxRounds, watch.observer ? 4 : promptDelivery ? 1 : 2 ** watch.quiet);
    }

    window.__pakeRunRecipeLoops = function (nextForeground, delivery, cadence = 2000) {
      const refreshed = (nextForeground && !foreground) || interval !== cadence;
      interval = cadence;
      const maxRounds = Math.max(1, Math.min(4, Math.floor(30_000 / cadence)));
      foreground = nextForeground;
      // Registering a callback during a legacy round runs it immediately,
      // and it joins future rounds. Preserve duplicate registrations.
      const pending = watches.length ? watches.slice() : null;
      loops.forEach(run);
      if (!pending) return;
      for (const watch of pending) {
        if (watch.registered) runWatch(watch, refreshed, foreground || delivery, maxRounds);
      }
    };
    window.__pakeStopRecipeObservers = stopObservers;
    window.addEventListener?.('pagehide', stopObservers);
    document.addEventListener('freeze', stopObservers);

    return {
      setBadge: function(direct, indirect){ window.__pakeSetBadge(direct, indirect); },
      safeParseInt: function(v){ var n=parseInt(v,10); return isNaN(n)?0:n; },
      injectCSS: function(){}, injectJSUnsafe: function(){},
      setDialogTitle: function(){}, handleDarkMode: function(){},
      loop: function(cb){ loops.push(cb); run(cb); },
      watchBadge: function(callback, options = {}) {
        if (typeof callback !== 'function') return () => {};
        const { target, attributes } = options ?? {};
        const watch = {
          registered: true, callback, target: typeof target === 'function' ? target : null,
          attributes: Array.isArray(attributes)
            ? attributes.slice(0, 16).filter(name => typeof name === 'string' && name.length <= 64) : [],
          observer: null, nodes: [], dirty: true, quiet: 0, remaining: 1,
        };
        watches.push(watch);
        run(callback);
        return () => {
          watch.registered = false;
          disconnect(watch);
          const index = watches.indexOf(watch);
          if (index !== -1) watches.splice(index, 1);
        };
      }
    };
  }

  function startRecipe(){
    runRecipe.call(this, createFerdium());
  }

  // The appended recipe has its own scope and CommonJS-compatible bindings.
  function runRecipe(Ferdium){
    try {
      var module = { exports: {} };
      var exports = module.exports;
      var __dirname = '';
      function require(m){ if(m==='path') return { join: function(){ return Array.prototype.slice.call(arguments).join('/'); } }; return {}; }

      window.Ferdium = Ferdium;
