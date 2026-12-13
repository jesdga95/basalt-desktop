// macOS keeps room for the traffic lights in the sidebar header; in full screen they are hidden, so the window gets the
// class `fs` and the logo takes their place (body.fs in app.css).
export function trackFullScreen(
  win: { isFullScreen(): Promise<boolean>; onFullScreen(cb: (on: boolean) => void): () => void },
  body: { classList: { toggle(name: string, on: boolean): unknown } },
): void {
  win.onFullScreen((on) => body.classList.toggle("fs", on));
  void win.isFullScreen().then((on) => body.classList.toggle("fs", on)).catch(() => undefined);
}
