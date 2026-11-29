// Read page-owned signals without giving service pages any native authority.
(function () {
  const limit = 1_000_000;
  function bounded(value) {
    return Number.isInteger(value) ? Math.min(limit, Math.max(0, value)) : 0;
  }

  function sample() {
    const components = window.__pakeBadge;
    const hasComponents = components !== null && typeof components === 'object' && !Array.isArray(components);
    const apiBadge = window.__pakeAppBadge;
    return [
      bounded(parseInt(window.__pakeUnread)),
      hasComponents ? bounded(components.direct) : null,
      hasComponents ? bounded(components.indirect) : null,
      Number.isInteger(apiBadge) && apiBadge >= 0 && apiBadge < 2 ** 64 ? bounded(apiBadge) : null,
    ];
  }

  window.__pakeBadgeKey = () => sample().join(',');
  window.__pakePollBadges = function (acknowledged, foreground, delivery, interval, notesSince) {
    try { window.__pakeRunRecipeLoops?.(foreground, delivery, interval, notesSince); } catch (_) {}
    const counts = sample();
    const changed = acknowledged !== counts.join(',');
    const queue = window.__pakeNotifQueue;
    const hasNotes = Array.isArray(queue) && queue.length > 0;
    if (!changed && !hasNotes && notesSince == null) return null;

    const output = {};
    if (changed) {
      const [u, direct, indirect, a] = counts;
      output.u = u;
      if (direct !== null) output.b = { direct, indirect };
      if (a !== null) output.a = a;
    }
    if (hasNotes) {
      window.__pakeNotifQueue = [];
      output.n = queue.slice(0, 8).filter(value =>
        notesSince == null || value.queuedAt >= notesSince
      ).map(function (value) {
        return {
          title: String(value.title || '').slice(0, 160),
          body: String(value.body || '').slice(0, 1024),
        };
      });
    }
    return output;
  };
})();
