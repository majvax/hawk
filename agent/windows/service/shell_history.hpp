#pragma once

#include <algorithm>
#include <cstddef>
#include <format>
#include <map>
#include <span>
#include <string>
#include <string_view>

namespace hawk::service {

// The last of a terminal's output, for whoever comes back to it. What falls
// off the front is dropped at a point a terminal can start reading from,
// and the modes it had set (the alternate screen, a hidden cursor, bracketed
// paste) are remembered, or a full-screen program would come back drawn over
// the wrong screen.
class ShellHistory {
public:
    explicit ShellHistory(std::size_t keep) : keep_(keep) {}

    void append(std::span<const std::byte> data) {
        output_.append(reinterpret_cast<const char*>(data.data()), data.size());
        // Now and then rather than every time: it moves everything kept.
        if (output_.size() > keep_ * 2) {
            trim();
        }
    }

    // What to write to an empty terminal to get back to here.
    [[nodiscard]] std::string replay() {
        trim();
        std::string text;
        for (const auto& [mode, on] : modes_) {
            text += std::format("\x1b[?{}{}", mode, on ? 'h' : 'l');
        }
        return text + output_;
    }

    // Whether some of it is gone, so that a replay may not be the whole
    // picture.
    [[nodiscard]] bool truncated() const { return truncated_; }

private:
    void trim() {
        if (output_.size() <= keep_) {
            return;
        }
        // An escape sequence's start, or a new line. Failing both, at least
        // not the middle of a character.
        const std::size_t least = output_.size() - keep_;
        std::size_t       cut = output_.find_first_of("\x1b\n", least);
        if (cut == std::string::npos) {
            cut = least;
            while (cut < output_.size() && (static_cast<unsigned char>(output_[cut]) & 0xC0U) == 0x80U) {
                ++cut;
            }
        } else if (output_[cut] == '\n') {
            ++cut;
        }
        remember_modes(std::string_view(output_).substr(0, cut));
        output_.erase(0, cut);
        truncated_ = true;
    }

    // ESC [ ? 25 ; 1049 h: on, or l: off.
    void remember_modes(std::string_view text) {
        constexpr std::string_view kStart = "\x1b[?";
        for (std::size_t at = text.find(kStart); at != std::string_view::npos; at = text.find(kStart, at)) {
            at += kStart.size();
            const std::size_t end = std::min(text.find_first_not_of("0123456789;", at), text.size());
            if (end == text.size() || (text[end] != 'h' && text[end] != 'l')) {
                continue;
            }
            int mode = 0;
            for (const char c : text.substr(at, end - at + 1)) {
                if (c >= '0' && c <= '9') {
                    mode = std::min(mode * 10 + (c - '0'), 100'000);
                } else {
                    if (mode > 0) {
                        modes_[mode] = text[end] == 'h';
                    }
                    mode = 0;
                }
            }
        }
    }

    std::size_t         keep_;
    std::string         output_;
    std::map<int, bool> modes_;
    bool                truncated_ = false;
};

}  // namespace hawk::service
