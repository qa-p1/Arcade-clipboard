#include <flutter/dart_project.h>
#include <flutter/flutter_view_controller.h>
#include <windows.h>

#include <algorithm>
#include <string>
#include <vector>

#include "flutter_window.h"
#include "utils.h"

namespace {

constexpr char kUsage[] =
    "Usage: clipboard [OPTION]\n"
    "\n"
    "  --show              Show the window of the running instance, or start the app\n"
    "  --hide              Hide the window of the running instance\n"
    "  --toggle            Show or hide the window\n"
    "  --overlay           Open the picker in the running instance, or start the app and open it\n"
    "  --settings          Open Settings in the running instance, or start the app and open it\n"
    "  --background        Start without showing the window (Launch at login)\n"
    "  --status            Print one line of JSON: version, whether it runs, Link state\n"
    "  --restart           Restart the running instance\n"
    "  --quit              Quit the running instance\n"
    "  --version           Print the version\n"
    "  --integration-status\n"
    "                      Print the installation integration status as JSON\n"
    "  --arcade-manifest   Print the Arcade Link manifest\n"
    "  -h, --help          Print this help\n";

bool IsRedirectedHandle(HANDLE handle) {
  if (handle == nullptr || handle == INVALID_HANDLE_VALUE) {
    return false;
  }
  const DWORD type = ::GetFileType(handle);
  return type == FILE_TYPE_PIPE || type == FILE_TYPE_DISK;
}

bool WriteToStdHandle(DWORD std_handle, const std::string& text) {
  HANDLE handle = ::GetStdHandle(std_handle);
  if (handle == nullptr || handle == INVALID_HANDLE_VALUE) {
    return false;
  }
  const char* data = text.data();
  size_t remaining = text.size();
  while (remaining > 0) {
    DWORD written = 0;
    const DWORD chunk = static_cast<DWORD>(
        (std::min)(remaining, static_cast<size_t>(0x40000000)));
    if (!::WriteFile(handle, data, chunk, &written, nullptr) || written == 0) {
      return false;
    }
    data += written;
    remaining -= written;
  }
  return true;
}

HMODULE LoadCoreLibrary() {
  wchar_t executable[32768] = {};
  const DWORD length =
      ::GetModuleFileNameW(nullptr, executable, static_cast<DWORD>(32768));
  if (length == 0 || length >= 32768) {
    return nullptr;
  }
  std::wstring path(executable, length);
  const size_t slash = path.find_last_of(L"\\/");
  if (slash == std::wstring::npos) {
    return nullptr;
  }
  path = path.substr(0, slash + 1) + L"arcade_core.dll";
  return ::LoadLibraryW(path.c_str());
}

bool HasArg(const std::vector<std::string>& args, const char* flag) {
  return std::find(args.begin(), args.end(), flag) != args.end();
}

bool IsKnownArg(const std::string& arg) {
  static constexpr const char* kKnown[] = {
      "--show",     "--hide",   "--toggle",   "--overlay",
      "--settings", "--background", "--status", "--restart",
      "--quit",     "--version", "--integration-status",
      "--arcade-manifest", "-h", "--help",
  };
  for (const char* known : kKnown) {
    if (arg == known) {
      return true;
    }
  }
  return false;
}

// Handles CLI-only commands natively before Flutter/Impeller initializes so
// queries return immediately with zero GPU overhead and clean stderr.
// Returns >= 0 exit code if handled, or -1 to fall through to Flutter.
int TryHandleCliBeforeFlutter(const std::vector<std::string>& args) {
  for (const std::string& arg : args) {
    if (!IsKnownArg(arg)) {
      WriteToStdHandle(STD_ERROR_HANDLE,
                       "clipboard: unknown option: " + arg + "\n\n" + kUsage);
      return 2;
    }
  }
  if (HasArg(args, "--help") || HasArg(args, "-h")) {
    WriteToStdHandle(STD_OUTPUT_HANDLE, kUsage);
    return 0;
  }
  if (HasArg(args, "--version")) {
    std::string version(FLUTTER_VERSION);
    const size_t plus = version.find('+');
    if (plus != std::string::npos) {
      version.resize(plus);
    }
    WriteToStdHandle(STD_OUTPUT_HANDLE,
                     "Arcade Clipboard " + version + "\n");
    return 0;
  }
  using StringFn = char* (*)();
  using FreeFn = void (*)(char*);
  using IntFn = int (*)();

  const bool want_status = HasArg(args, "--status");
  const bool want_manifest = HasArg(args, "--arcade-manifest");
  const bool want_restart = HasArg(args, "--restart");
  const bool want_quit = HasArg(args, "--quit");
  const bool want_integration_status = HasArg(args, "--integration-status");
  if (!want_status && !want_manifest && !want_restart && !want_quit &&
      !want_integration_status) {
    return -1;
  }

  HMODULE core = LoadCoreLibrary();
  if (!core) {
    return -1;
  }
  auto free_string = reinterpret_cast<FreeFn>(
      ::GetProcAddress(core, "arcade_clipboard_free_string"));

  if (want_status && free_string) {
    auto fn = reinterpret_cast<StringFn>(
        ::GetProcAddress(core, "arcade_clipboard_status_line"));
    if (fn) {
      char* text = fn();
      if (text) {
        std::string output(text);
        free_string(text);
        output.push_back('\n');
        WriteToStdHandle(STD_OUTPUT_HANDLE, output);
        return 0;
      }
    }
    return -1;
  }
  if (want_manifest && free_string) {
    auto fn = reinterpret_cast<StringFn>(
        ::GetProcAddress(core, "arcade_clipboard_manifest_json"));
    if (fn) {
      char* text = fn();
      if (text) {
        std::string output(text);
        free_string(text);
        output.push_back('\n');
        WriteToStdHandle(STD_OUTPUT_HANDLE, output);
        return 0;
      }
    }
    return -1;
  }
  if (want_integration_status && free_string) {
    auto fn = reinterpret_cast<StringFn>(
        ::GetProcAddress(core, "arcade_clipboard_install_status_json"));
    if (fn) {
      char* text = fn();
      if (text) {
        std::string output(text);
        free_string(text);
        output.push_back('\n');
        WriteToStdHandle(STD_OUTPUT_HANDLE, output);
        return 0;
      }
    }
    return -1;
  }
  if (want_restart) {
    auto fn = reinterpret_cast<IntFn>(
        ::GetProcAddress(core, "arcade_clipboard_restart_running"));
    if (fn) {
      const int code = fn();
      if (code == 0) {
        return 0;
      }
      if (code == 1) {
        WriteToStdHandle(
            STD_ERROR_HANDLE,
            "Arcade Clipboard: Bad state: Arcade Clipboard isn't running.\n");
        return 1;
      }
    }
    return -1;
  }
  if (want_quit) {
    auto fn = reinterpret_cast<IntFn>(
        ::GetProcAddress(core, "arcade_clipboard_quit_running"));
    if (fn) {
      const int code = fn();
      if (code >= 0) {
        return code;
      }
    }
    return -1;
  }
  return -1;
}

}  // namespace

int APIENTRY wWinMain(_In_ HINSTANCE instance, _In_opt_ HINSTANCE prev,
                      _In_ wchar_t *command_line, _In_ int show_command) {
  // Preserve redirected pipe/file handles across AttachConsole(), which
  // otherwise overwrites STD_OUTPUT_HANDLE / STD_ERROR_HANDLE with CONOUT$
  // when launched from a console host (e.g. Start-Process -RedirectStandardOutput).
  const HANDLE inherited_stdout = ::GetStdHandle(STD_OUTPUT_HANDLE);
  const HANDLE inherited_stderr = ::GetStdHandle(STD_ERROR_HANDLE);
  const bool stdout_redirected = IsRedirectedHandle(inherited_stdout);
  const bool stderr_redirected = IsRedirectedHandle(inherited_stderr);

  // Attach to console when present (e.g., 'flutter run') or create a
  // new console when running with a debugger.
  if (!::AttachConsole(ATTACH_PARENT_PROCESS) && ::IsDebuggerPresent()) {
    CreateAndAttachConsole();
  }
  if (stdout_redirected) {
    ::SetStdHandle(STD_OUTPUT_HANDLE, inherited_stdout);
  }
  if (stderr_redirected) {
    ::SetStdHandle(STD_ERROR_HANDLE, inherited_stderr);
  }

  std::vector<std::string> command_line_arguments =
      GetCommandLineArguments();

  // Answer headless CLI flags before booting Flutter/Impeller.
  const int cli_exit = TryHandleCliBeforeFlutter(command_line_arguments);
  if (cli_exit >= 0) {
    return cli_exit;
  }

  // Initialize COM, so that it is available for use in the library and/or
  // plugins.
  ::CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);

  const bool start_hidden =
      HasArg(command_line_arguments, "--background") ||
      HasArg(command_line_arguments, "--overlay") ||
      HasArg(command_line_arguments, "--hide") ||
      HasArg(command_line_arguments, "--status") ||
      HasArg(command_line_arguments, "--restart") ||
      HasArg(command_line_arguments, "--quit") ||
      HasArg(command_line_arguments, "--arcade-manifest") ||
      HasArg(command_line_arguments, "--integration-status");

  flutter::DartProject project(L"data");
  project.set_dart_entrypoint_arguments(std::move(command_line_arguments));

  FlutterWindow window(project, start_hidden);
  Win32Window::Point origin(10, 10);
  Win32Window::Size size(1000, 680);
  if (!window.Create(L"Arcade Clipboard", origin, size)) {
    return EXIT_FAILURE;
  }
  window.SetQuitOnClose(true);

  ::MSG msg;
  while (::GetMessage(&msg, nullptr, 0, 0)) {
    ::TranslateMessage(&msg);
    ::DispatchMessage(&msg);
  }

  ::CoUninitialize();
  return EXIT_SUCCESS;
}
