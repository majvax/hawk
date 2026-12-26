#include "picture_clipboard.h"

#include <cstring>

namespace {

// The format browsers and Office use.
UINT PngFormat() {
  static const UINT format = ::RegisterClipboardFormatW(L"PNG");
  return format;
}

// Another app may have it open for a moment.
class OpenedClipboard {
 public:
  explicit OpenedClipboard(HWND window) {
    for (int tries = 0; tries < 10 && !open_; ++tries) {
      if (tries > 0) {
        ::Sleep(10);
      }
      open_ = ::OpenClipboard(window) != FALSE;
    }
  }
  ~OpenedClipboard() {
    if (open_) {
      ::CloseClipboard();
    }
  }
  OpenedClipboard(const OpenedClipboard&) = delete;
  OpenedClipboard& operator=(const OpenedClipboard&) = delete;

  bool open() const { return open_; }

 private:
  bool open_ = false;
};

std::vector<uint8_t> Get(UINT format) {
  std::vector<uint8_t> bytes;
  HANDLE memory = format != 0 && ::IsClipboardFormatAvailable(format)
                      ? ::GetClipboardData(format)
                      : nullptr;
  if (!memory) {
    return bytes;
  }
  if (const void* data = ::GlobalLock(memory)) {
    const auto* start = static_cast<const uint8_t*>(data);
    bytes.assign(start, start + ::GlobalSize(memory));
    ::GlobalUnlock(memory);
  }
  return bytes;
}

bool Put(UINT format, const std::vector<uint8_t>& bytes) {
  if (format == 0 || bytes.empty()) {
    return false;
  }
  HGLOBAL memory = ::GlobalAlloc(GMEM_MOVEABLE, bytes.size());
  if (!memory) {
    return false;
  }
  if (void* data = ::GlobalLock(memory)) {
    std::memcpy(data, bytes.data(), bytes.size());
    ::GlobalUnlock(memory);
    if (::SetClipboardData(format, memory)) {
      return true;  // It's the clipboard's now.
    }
  }
  ::GlobalFree(memory);
  return false;
}

}  // namespace

std::optional<std::vector<uint8_t>> ReadPicture(HWND window) {
  OpenedClipboard clipboard(window);
  if (!clipboard.open()) {
    return std::nullopt;
  }
  std::vector<uint8_t> png = Get(PngFormat());
  // Windows makes one from the other kinds of bitmap.
  return png.empty() ? Get(CF_DIB) : png;
}

bool WritePicture(HWND window, const std::vector<uint8_t>& png,
                  const std::vector<uint8_t>& dib) {
  OpenedClipboard clipboard(window);
  if (!clipboard.open() || !::EmptyClipboard()) {
    return false;
  }
  const bool has_png = Put(PngFormat(), png);
  const bool has_dib = Put(CF_DIB, dib);
  return has_png || has_dib;
}
