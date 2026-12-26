#pragma once

#include "win_util.hpp"

#include <expected>
#include <memory>
#include <optional>
#include <string>

// A folder a viewer sent, packed into one file: however many files it
// holds, it arrives, resumes and is checked as one (files.hpp).
//
//   8 bytes   the index's length, little-endian
//   index     JSON: [{"path": "sub/a.txt", "size": 5}, {"path": "empty"}]
//   the files' contents, one after the other, in that order
//
// Paths are relative to the folder, with "/" between names. One without a
// size is a folder, only listed when it's empty.
namespace hawk::service {

// Unpacks one into a hidden folder beside it, as the user and on a thread
// of its own, and gives it its name once it's all there: `name`, or
// "name (1)" if that's taken. Nothing in the pack can name a place outside
// that folder. What was packed is deleted then, or if it's malformed.
class FolderUnpack {
public:
    // `packed` is a partial file in `dir`.
    FolderUnpack(win::UniqueHandle user, std::wstring dir, std::wstring packed, std::wstring name);
    // Gives up, if it isn't over: nothing unpacked is left.
    ~FolderUnpack();
    FolderUnpack(const FolderUnpack&) = delete;
    FolderUnpack& operator=(const FolderUnpack&) = delete;
    FolderUnpack(FolderUnpack&&) = delete;
    FolderUnpack& operator=(FolderUnpack&&) = delete;

    [[nodiscard]] const std::wstring& packed() const;

    // Nothing until it's over, then the name it got or why it has none.
    [[nodiscard]] std::optional<std::expected<std::wstring, std::string>> result() const;

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
};

// Deletes a folder and what's in it; links in it, not what they lead to.
void remove_folder(const std::wstring& path);

}  // namespace hawk::service
