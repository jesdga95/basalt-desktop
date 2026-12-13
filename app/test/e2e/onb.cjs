// Shared by the onboarding plans: no onboarding screen scrolls, at the smallest window and at the plan's size.
module.exports.fits = async ({ js, resize, shot }, name) => {
  for (const [w, h] of [[960, 640], [1440, 900]]) {
    await resize(w, h);
    const m = await js(`(() => { const s = document.scrollingElement, o = document.querySelector(".onb"), sc = document.querySelector(".onb .screen");
      const r = sc && sc.getBoundingClientRect(), b = o && o.getBoundingClientRect();
      return { doc: s.scrollHeight - s.clientHeight, onb: o ? o.scrollHeight - o.clientHeight : null, onbW: o ? o.scrollWidth - o.clientWidth : null,
        inside: r && b ? r.top >= b.top - 1 && r.bottom <= b.bottom + 1 && r.right <= b.right + 1 : null, h: window.innerHeight }; })()`);
    if (m.doc > 0 || m.onb > 0 || m.onbW > 0 || m.inside === false) throw new Error(`${name} does not fit at ${w}x${h}: ${JSON.stringify(m)}`);
    if (w === 960) await shot(`${name}-min`);
  }
};
