#ifndef RUNNER_PICTURE_CLIPBOARD_H_
#define RUNNER_PICTURE_CLIPBOARD_H_

#include <windows.h>

#include <cstdint>
#include <optional>
#include <vector>

// Pictures on the Windows clipboard, for app/lib/picture_clipboard.dart, which
// turns bitmaps into PNGs and back.

// A PNG, or a packed DIB (CF_DIB) from an app that put no PNG there. Empty
// when there's no picture, nullopt when the clipboard can't be opened.
std::optional<std::vector<uint8_t>> ReadPicture(HWND window);

// Puts both on the clipboard: many apps only paste the DIB.
bool WritePicture(HWND window, const std::vector<uint8_t>& png,
                  const std::vector<uint8_t>& dib);

#endif  // RUNNER_PICTURE_CLIPBOARD_H_
