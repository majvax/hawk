#include "drop.hpp"

#include "common/drop_pipe.hpp"
#include "displays.hpp"

#include <windows.h>
#include <objbase.h>
#include <ole2.h>
#include <shlobj.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <charconv>
#include <chrono>
#include <cmath>
#include <cstdlib>
#include <string_view>
#include <thread>
#include <vector>

namespace hawk::capture {

namespace {

using namespace std::chrono_literals;

// The window under the pointer when the button goes down, so that pressing
// it here doesn't press on anything. Gone as soon as the drag has begun.
constexpr wchar_t kClass[] = L"HawkDrop";
constexpr int     kSide = 9;

// How long what's there gets to say whether it takes the files, and the
// most a drag may take before it's given up.
constexpr auto kHover = 400ms;
constexpr auto kStep = 25ms;
constexpr auto kGiveUp = 5s;
// How long whoever took the files may go on reading them from this process.
constexpr auto kLinger = 10min;

[[nodiscard]] std::optional<double> number(std::string_view text) {
    double     value = 0;
    const auto [end, error] = std::from_chars(text.data(), text.data() + text.size(), value);
    if (error != std::errc{} || end != text.data() + text.size() || !std::isfinite(value)) {
        return std::nullopt;
    }
    return std::clamp(value, 0.0, 1.0);
}

// The pixel of the desktop a point of that display is, as InputChannel has it.
[[nodiscard]] std::optional<POINT> pixel(double x, double y, std::string_view chosen, bool primary_only) {
    const auto displays = list_displays(primary_only);
    const auto id = pick_display(displays, chosen);
    std::optional<DesktopBounds> bounds;
    for (const auto& display : displays) {
        if (id != all_displays && display.id != id) {
            continue;
        }
        if (!bounds.has_value()) {
            bounds = display.bounds;
            continue;
        }
        bounds->left = std::min(bounds->left, display.bounds.left);
        bounds->top = std::min(bounds->top, display.bounds.top);
        bounds->right = std::max(bounds->right, display.bounds.right);
        bounds->bottom = std::max(bounds->bottom, display.bounds.bottom);
    }
    if (!bounds.has_value()) {
        return std::nullopt;
    }
    const auto width = std::max(1L, static_cast<long>(bounds->right - bounds->left));
    const auto height = std::max(1L, static_cast<long>(bounds->bottom - bounds->top));
    return POINT{.x = static_cast<long>(bounds->left) + std::lround(x * static_cast<double>(width - 1)),
                 .y = static_cast<long>(bounds->top) + std::lround(y * static_cast<double>(height - 1))};
}

[[nodiscard]] std::wstring class_of(HWND window) {
    std::array<wchar_t, 256> name{};
    const int length = GetClassNameW(window, name.data(), static_cast<int>(name.size()));
    return {name.data(), static_cast<std::size_t>(std::max(0, length))};
}

// What's at a point. The desktop is one place whichever of its windows
// happens to be there, and an Explorer window another once it shows another
// folder.
struct Place {
    HWND         window = nullptr;
    std::wstring folder;

    bool operator==(const Place&) const = default;
};

[[nodiscard]] Place place_at(POINT point) {
    HWND window = WindowFromPoint(point);
    if (window == nullptr) {
        return {};
    }
    window = GetAncestor(window, GA_ROOT);
    const auto name = class_of(window);
    if (name == L"Progman" || name == L"WorkerW") {
        return {.window = GetDesktopWindow(), .folder = {}};
    }
    Place place{.window = window, .folder = {}};
    if (name == L"CabinetWClass") {
        std::array<wchar_t, 1024> title{};
        const int length = GetWindowTextW(window, title.data(), static_cast<int>(title.size()));
        place.folder.assign(title.data(), static_cast<std::size_t>(std::max(0, length)));
    }
    return place;
}

// Whether the user's own desktop is what's on screen: not the lock screen,
// nor a UAC prompt, which nothing of the user's can reach.
[[nodiscard]] bool on_own_desktop() {
    HDESK desktop = OpenInputDesktop(0, FALSE, DESKTOP_READOBJECTS);
    if (desktop == nullptr) {
        return false;
    }
    std::array<wchar_t, 64> name{};
    const BOOL named = GetUserObjectInformationW(desktop, UOI_NAME, name.data(), sizeof(name), nullptr);
    CloseDesktop(desktop);
    return named != FALSE && lstrcmpiW(name.data(), L"Default") == 0;
}

// Every path hawk-service writes, until it closes its end.
[[nodiscard]] std::vector<std::wstring> read_paths() {
    std::string            text;
    std::array<char, 4096> buffer{};
    DWORD                  read = 0;
    while (ReadFile(GetStdHandle(STD_INPUT_HANDLE), buffer.data(), static_cast<DWORD>(buffer.size()), &read, nullptr) !=
               FALSE &&
           read != 0) {
        text.append(buffer.data(), read);
    }
    std::vector<std::wstring> paths;
    for (std::size_t start = 0;;) {
        const auto end = text.find('\0', start);
        if (end == std::string::npos) {
            return paths;
        }
        const auto length = static_cast<int>(end - start);
        std::wstring path(static_cast<std::size_t>(length), L'\0');
        const int    units = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text.data() + start, length, path.data(),
                                                 static_cast<int>(path.size()));
        if (units > 0) {
            path.resize(static_cast<std::size_t>(units));
            paths.push_back(std::move(path));
        }
        start = end + 1;
    }
}

// The files as Explorer itself would drag them. They're all in one folder.
[[nodiscard]] IDataObject* data_of(const std::vector<std::wstring>& paths) {
    std::vector<PIDLIST_ABSOLUTE> items;
    std::vector<PCUITEMID_CHILD>  children;
    for (const auto& path : paths) {
        PIDLIST_ABSOLUTE item = nullptr;
        if (SUCCEEDED(SHParseDisplayName(path.c_str(), nullptr, &item, 0, nullptr))) {
            items.push_back(item);
            children.push_back(ILFindLastID(item));
        }
    }
    IDataObject* data = nullptr;
    if (!items.empty() && items.size() == paths.size()) {
        PIDLIST_ABSOLUTE folder = ILCloneFull(items.front());
        ILRemoveLastID(folder);
        if (FAILED(SHCreateDataObject(folder, static_cast<UINT>(children.size()), children.data(), nullptr,
                                      IID_IDataObject, reinterpret_cast<void**>(&data)))) {
            data = nullptr;
        }
        CoTaskMemFree(folder);
    }
    for (auto* item : items) {
        CoTaskMemFree(item);
    }
    return data;
}

// Moves the pointer to a pixel of the desktop, or presses or releases its
// left button there, as a mouse would.
void mouse(POINT point, DWORD flags) {
    const auto across = [](long at, int start, int length) {
        return std::lround(static_cast<double>(at - start) * 65535.0 / std::max(1, length - 1));
    };
    INPUT input{};
    input.type = INPUT_MOUSE;
    input.mi.dx = across(point.x, GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN));
    input.mi.dy = across(point.y, GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
    input.mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | flags;
    SendInput(1, &input, sizeof(input));
}

[[nodiscard]] bool pointer_near(POINT point) {
    POINT now{};
    return GetCursorPos(&now) != FALSE && std::abs(now.x - point.x) <= 2 && std::abs(now.y - point.y) <= 2;
}

#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wnon-virtual-dtor"  // COM's own have none either
// The dragging side: lets go at `point` and nowhere else. The viewer's own
// mouse, or the one on the PC's desk, may move the pointer meanwhile.
class Source final : public IDropSource {
public:
    explicit Source(POINT point) : point_(point) {}

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID id, void** object) override {
        if (id == IID_IUnknown || id == IID_IDropSource) {
            *object = static_cast<IDropSource*>(this);
            AddRef();
            return S_OK;
        }
        *object = nullptr;
        return E_NOINTERFACE;
    }
    // It lives in run_drop's frame.
    ULONG STDMETHODCALLTYPE AddRef() override { return 2; }
    ULONG STDMETHODCALLTYPE Release() override { return 1; }

    HRESULT STDMETHODCALLTYPE QueryContinueDrag(BOOL escape, DWORD keys) override {
        if (escape != FALSE || cancelled) {
            return DRAGDROP_S_CANCEL;
        }
        if ((keys & MK_LBUTTON) != 0 || !pointer_near(point_)) {
            return S_OK;
        }
        return DRAGDROP_S_DROP;
    }

    HRESULT STDMETHODCALLTYPE GiveFeedback(DWORD effect) override {
        taken = effect != DROPEFFECT_NONE;
        return DRAGDROP_S_USEDEFAULTCURSORS;
    }

    std::atomic<bool> cancelled = false;
    // Whether what's under the pointer would take the files.
    std::atomic<bool> taken = false;

private:
    POINT point_;
};
#pragma GCC diagnostic pop

struct Drag {
    POINT        point;
    IDataObject* data;
    Source       source;
    HRESULT      result = E_FAIL;
    // The left button went down here.
    std::atomic<bool> begun = false;
    std::atomic<bool> over = false;
};

LRESULT CALLBACK on_message(HWND window, UINT message, WPARAM wparam, LPARAM lparam) {
    if (message == WM_LBUTTONDOWN) {
        auto* drag = reinterpret_cast<Drag*>(GetWindowLongPtrW(window, GWLP_USERDATA));
        if (drag != nullptr && !drag->begun.exchange(true)) {
            DWORD effect = DROPEFFECT_NONE;
            // Moving is what Explorer does by itself on the same drive, and
            // then nothing stays behind in the drop folder.
            drag->result = SHDoDragDrop(window, drag->data, &drag->source,
                                        DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK, &effect);
            drag->over = true;
        }
        return 0;
    }
    return DefWindowProcW(window, message, wparam, lparam);
}

// The hand on the mouse, on a thread of its own: SHDoDragDrop returns only
// once it has let go.
void move_mouse(HWND window, Drag& drag) {
    const auto started = std::chrono::steady_clock::now();
    const auto late = [&] { return std::chrono::steady_clock::now() - started > kGiveUp; };
    // Not while someone holds a button: it'd be theirs that is let go.
    while (GetAsyncKeyState(VK_LBUTTON) < 0 && !late()) {
        std::this_thread::sleep_for(kStep);
    }
    mouse(drag.point, 0);
    mouse(drag.point, MOUSEEVENTF_LEFTDOWN);
    while (!drag.begun && !late()) {
        std::this_thread::sleep_for(kStep);
    }
    SetWindowPos(window, nullptr, 0, 0, 0, 0,
                 SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
    // OLE only looks when the mouse moves, so it does, by a pixel.
    auto nudge = [&, aside = false]() mutable {
        aside = !aside;
        mouse({.x = drag.point.x + (aside ? 1 : 0), .y = drag.point.y}, 0);
        std::this_thread::sleep_for(kStep);
    };
    for (auto held = 0ms; held < kHover && !drag.over && !late(); held += kStep) {
        nudge();
    }
    mouse(drag.point, MOUSEEVENTF_LEFTUP);
    while (!drag.over) {
        drag.source.cancelled = late();
        nudge();
    }
}

void pump_messages() {
    MSG message{};
    while (PeekMessageW(&message, nullptr, 0, 0, PM_REMOVE) != FALSE) {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
}

[[nodiscard]] ipc::DropResult drop(POINT point, IDataObject* data) {
    WNDCLASSW window_class{};
    window_class.lpfnWndProc = on_message;
    window_class.hInstance = GetModuleHandleW(nullptr);
    window_class.lpszClassName = kClass;
    RegisterClassW(&window_class);
    HWND window = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED, kClass, L"", WS_POPUP,
                                  point.x - kSide / 2, point.y - kSide / 2, kSide, kSide, nullptr, nullptr,
                                  window_class.hInstance, nullptr);
    if (window == nullptr) {
        return ipc::DropResult::failed;
    }
    // Next to invisible, but there for the mouse.
    SetLayeredWindowAttributes(window, 0, 1, LWA_ALPHA);
    Drag drag{.point = point, .data = data, .source = Source(point)};
    SetWindowLongPtrW(window, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(&drag));
    ShowWindow(window, SW_SHOWNOACTIVATE);
    pump_messages();

    POINT before{};
    GetCursorPos(&before);
    const auto   deadline = std::chrono::steady_clock::now() + kGiveUp + 1s;
    std::jthread hand([&] { move_mouse(window, drag); });
    while (!drag.over && std::chrono::steady_clock::now() < deadline) {
        MsgWaitForMultipleObjects(0, nullptr, FALSE, 50, QS_ALLINPUT);
        pump_messages();
    }
    drag.over = true;
    hand.join();
    SetCursorPos(before.x, before.y);
    DestroyWindow(window);
    if (drag.result != DRAGDROP_S_DROP) {
        return ipc::DropResult::failed;
    }
    return drag.source.taken ? ipc::DropResult::dropped : ipc::DropResult::refused;
}

void answer(ipc::DropResult result) {
    DWORD      written = 0;
    const auto byte = static_cast<char>(result);
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), &byte, 1, &written, nullptr);
}

}  // namespace

std::optional<int> run_drop(std::span<char* const> args) {
    const auto asked = std::ranges::find(args, std::string_view("--drop"), [](const char* arg) { return std::string_view(arg); });
    if (asked == args.end()) {
        return std::nullopt;
    }
    if (args.end() - asked < 3) {
        return EXIT_FAILURE;
    }
    const auto x = number(asked[1]);
    const auto y = number(asked[2]);
    const bool named = args.end() - asked >= 5 && std::string_view(asked[3]) == "--display";
    if (!x.has_value() || !y.has_value()) {
        return EXIT_FAILURE;
    }
    const bool primary_only =
        std::ranges::any_of(args, [](const char* arg) { return std::string_view(arg) == "--primary-only"; });
    const auto point = pixel(*x, *y, named ? asked[4] : "", primary_only);
    const auto place = point.has_value() ? place_at(*point) : Place{};

    const auto paths = read_paths();
    if (paths.empty()) {
        return EXIT_SUCCESS;
    }
    if (!point.has_value() || place.window == nullptr || !on_own_desktop() || FAILED(OleInitialize(nullptr))) {
        answer(ipc::DropResult::failed);
        return EXIT_FAILURE;
    }
    if (place_at(*point) != place) {
        answer(ipc::DropResult::changed);
        return EXIT_FAILURE;
    }
    IDataObject* data = data_of(paths);
    if (data == nullptr) {
        answer(ipc::DropResult::failed);
        return EXIT_FAILURE;
    }
    const auto result = drop(*point, data);
    answer(result);

    // Whoever took them may still be copying, through `data`.
    const auto others = [data] {
        data->AddRef();
        return data->Release() > 1;
    };
    const auto deadline = std::chrono::steady_clock::now() + kLinger;
    while (result == ipc::DropResult::dropped && others() && std::chrono::steady_clock::now() < deadline) {
        MsgWaitForMultipleObjects(0, nullptr, FALSE, 200, QS_ALLINPUT);
        pump_messages();
    }
    data->Release();
    OleUninitialize();
    return result == ipc::DropResult::dropped ? EXIT_SUCCESS : EXIT_FAILURE;
}

}  // namespace hawk::capture
