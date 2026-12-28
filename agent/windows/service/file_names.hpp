#pragma once

#include <windows.h>

#include <cstddef>
#include <optional>
#include <span>
#include <string>
#include <string_view>

// Names for what viewers send (files.hpp, folder.hpp), safe to put behind a
// directory's path.
namespace hawk::service {

// What's still arriving, hidden: never listed, sent, or named by a viewer.
inline constexpr std::wstring_view kPartialPrefix = L".hawk-";
inline constexpr std::wstring_view kPartialSuffix = L".part";
inline constexpr std::wstring_view kUnpackingSuffix = L".dir";

// A name that can only ever mean something in the directory itself: the
// last path component, with whatever Windows reserves replaced, never a
// device and never one of our partial files. nullopt for text that isn't
// UTF-8.
[[nodiscard]] std::optional<std::wstring> sanitize_name(std::string_view utf8);

// "name.ext", or "name (1).ext", "name (2).ext"... whichever is free.
[[nodiscard]] std::optional<std::wstring> free_name(const std::wstring& dir, const std::wstring& name,
                                                    bool folder = false);

[[nodiscard]] bool write_all(HANDLE file, std::span<const std::byte> data);

}  // namespace hawk::service
