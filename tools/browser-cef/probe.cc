// Linux off-screen experiment. Only the built-in fixture is loaded.
// Send opaque BGRA frames to the GPUI example over a private pipe.
#include "include/cef_app.h"
#include "include/cef_client.h"
#include <cstdio>

class Probe final : public CefClient, public CefRenderHandler {
 public:
  CefRefPtr<CefRenderHandler> GetRenderHandler() override { return this; }

  void GetViewRect(CefRefPtr<CefBrowser>, CefRect& rect) override {
    rect = CefRect(0, 0, 960, 540);
  }

  void OnPaint(CefRefPtr<CefBrowser>, PaintElementType type, const RectList&,
               const void* pixels, int width, int height) override {
    if (type != PET_VIEW || width != 960 || height != 540) return;
    constexpr size_t bytes = 960 * 540 * 4;
    if (std::fwrite(pixels, 1, bytes, stdout) != bytes || std::fflush(stdout)) {
      CefQuitMessageLoop();
    }
  }

 private:
  IMPLEMENT_REFCOUNTING(Probe);
};

int main(int argc, char** argv) {
  CefMainArgs args(argc, argv);
  int code = CefExecuteProcess(args, nullptr, nullptr);
  if (code >= 0) return code;
  CefSettings settings;
  settings.windowless_rendering_enabled = true;
  if (!CefInitialize(args, settings, nullptr, nullptr)) return 1;
  CefWindowInfo window;
  window.SetAsWindowless(0);
  CefBrowserSettings browser;
  browser.windowless_frame_rate = 60;
  constexpr char page[] =
      "data:text/html,<style>body{background:linen;color:teal;font:48px sans-serif;"
      "padding:60px}div{width:80px;height:80px;background:teal;animation:move 2s "
      "linear infinite alternate}@keyframes move{to{transform:translateX(700px)}}"
      "</style>Basalt / CEF offscreen<p><div></div>";
  bool started = CefBrowserHost::CreateBrowser(window, new Probe, page, browser,
                                                nullptr, nullptr);
  if (started) CefRunMessageLoop();
  CefShutdown();
  return started ? 0 : 1;
}
