// What the browser knows of its user's settings (system_prefs.rs): whether
// things may move, the size of text, and high contrast.

// iPhone and iPad: Settings > Accessibility > Display & Text Size, which this
// font follows. It is 17 pixels usually.
const APPLE = "-apple-system-body";
const APPLE_USUAL = 17;
// Elsewhere: the font size in the browser's settings.
const USUAL = 16;

/** Calls `tell(reduced, scale, contrast)` now, and whenever one of them changes. */
export function watchSystem(tell) {
  const motion = matchMedia("(prefers-reduced-motion: reduce)");
  // more contrast, or a contrast theme of Windows
  const contrast = [matchMedia("(prefers-contrast: more)"), matchMedia("(forced-colors: active)")];
  const touch = navigator.maxTouchPoints > 0 && CSS.supports("font", APPLE);

  // a box as large as a letter: its size changes with the setting
  const probe = document.createElement("div");
  probe.setAttribute("aria-hidden", "true");
  probe.style.cssText = "position:absolute;visibility:hidden;pointer-events:none;top:0;left:0";
  if (touch) probe.style.font = APPLE;
  else probe.style.fontSize = "medium";
  probe.style.width = probe.style.height = "1em";
  document.body.append(probe);

  const say = () => {
    const size = parseFloat(getComputedStyle(probe).fontSize);
    tell(motion.matches, size / (touch ? APPLE_USUAL : USUAL), contrast.some((c) => c.matches));
  };
  motion.addEventListener("change", say);
  for (const c of contrast) c.addEventListener("change", say);
  new ResizeObserver(say).observe(probe);
  say();
}
