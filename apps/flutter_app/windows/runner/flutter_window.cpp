#include "flutter_window.h"

#include <malloc.h>

#include <optional>

#include "flutter/generated_plugin_registrant.h"

namespace {

constexpr UINT_PTR kStartupTrimTimerId = 1;
constexpr UINT_PTR kHideTrimTimerId = 2;
constexpr UINT kStartupTrimMs = 5000;
constexpr UINT kHideTrimMs = 2000;

void TrimWorkingSet() {
  _heapmin();
  ::SetProcessWorkingSetSize(::GetCurrentProcess(), static_cast<SIZE_T>(-1),
                             static_cast<SIZE_T>(-1));
}

}  // namespace

FlutterWindow::FlutterWindow(const flutter::DartProject& project,
                             bool start_hidden)
    : project_(project), start_hidden_(start_hidden) {}

FlutterWindow::~FlutterWindow() {}

bool FlutterWindow::OnCreate() {
  if (!Win32Window::OnCreate()) {
    return false;
  }

  RECT frame = GetClientArea();

  // The size here must match the window dimensions to avoid unnecessary surface
  // creation / destruction in the startup path.
  flutter_controller_ = std::make_unique<flutter::FlutterViewController>(
      frame.right - frame.left, frame.bottom - frame.top, project_);
  // Ensure that basic setup of the controller was successful.
  if (!flutter_controller_->engine() || !flutter_controller_->view()) {
    return false;
  }
  // Parent the Flutter view into this top-level HWND BEFORE registering
  // plugins so GetAncestor(..., GA_ROOT) resolves the top-level window in
  // arcade_desktop_bridge, window_manager, and hotkey_manager.
  SetChildContent(flutter_controller_->view()->GetNativeWindow());
  RegisterPlugins(flutter_controller_->engine());

  flutter_controller_->engine()->SetNextFrameCallback([this]() {
    ::SetTimer(GetHandle(), kStartupTrimTimerId, kStartupTrimMs, nullptr);
    if (!start_hidden_) {
      this->Show();
    }
  });

  // Flutter can complete the first frame before the "show window" callback is
  // registered. The following call ensures a frame is pending to ensure the
  // window is shown. It is a no-op if the first frame hasn't completed yet.
  flutter_controller_->ForceRedraw();

  return true;
}

void FlutterWindow::OnDestroy() {
  if (GetHandle()) {
    ::KillTimer(GetHandle(), kStartupTrimTimerId);
    ::KillTimer(GetHandle(), kHideTrimTimerId);
  }
  if (flutter_controller_) {
    flutter_controller_ = nullptr;
  }

  Win32Window::OnDestroy();
}

LRESULT
FlutterWindow::MessageHandler(HWND hwnd, UINT const message,
                              WPARAM const wparam,
                              LPARAM const lparam) noexcept {
  // Give Flutter, including plugins, an opportunity to handle window messages.
  if (flutter_controller_) {
    std::optional<LRESULT> result =
        flutter_controller_->HandleTopLevelWindowProc(hwnd, message, wparam,
                                                      lparam);
    if (result) {
      return *result;
    }
  }

  switch (message) {
    case WM_FONTCHANGE:
      flutter_controller_->engine()->ReloadSystemFonts();
      break;
    case WM_SHOWWINDOW:
      if (wparam == FALSE) {
        ::SetTimer(hwnd, kHideTrimTimerId, kHideTrimMs, nullptr);
      } else {
        ::KillTimer(hwnd, kHideTrimTimerId);
      }
      break;
    case WM_TIMER:
      if (wparam == kStartupTrimTimerId || wparam == kHideTrimTimerId) {
        ::KillTimer(hwnd, wparam);
        TrimWorkingSet();
        return 0;
      }
      break;
  }

  return Win32Window::MessageHandler(hwnd, message, wparam, lparam);
}
