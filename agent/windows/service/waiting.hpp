#pragma once

#include "crypto.hpp"
#include "e2e.hpp"

#include <cstdint>
#include <map>
#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <vector>

// Scripts that were left for this PC while it was off, which the relay hands
// over once it's back. As in client-core/src/waiting.rs, which has how
// they're sealed and signed, and agent/linux/src/waiting.rs, which this follows:
// change them together.
//
//   relay -> machine: waiting_script {run, statement, signature, grant, sealed}
//                     waiting_script_withdrawn {run, by}
//   machine -> relay: mailbox {statement, signature}
//                     waiting_script_done {run, by, problem?}
//
// Whoever may open a shell may leave one, and whether they still may is
// checked when it's here and not when it was left. It's then a run like any
// other (scripts.hpp). What can't be one is a run too, that failed, so that
// its sender gets to read why; but for these, which only the relay is told:
// `unreadable` (not for a key this PC still has), `refused` (its sender may
// not) and `expired`.
//
// One that's taken isn't taken again: they're remembered for as long as the
// relay could hand them over, in the file that has the keys. Without it, none
// of the old ones open.
namespace hawk::service {

// As it came.
struct LeftScript {
    std::string                    run;
    SignedStatement                order;
    std::optional<SignedStatement> grant;
    std::string                    sealed;  // base64
};

// One that's signed as it should be, by whom it says.
struct ScriptOrder {
    std::string  viewer;  // the sender's identity key, base64
    std::string  run;
    std::int64_t issued = 0;     // unix milliseconds
    std::int64_t not_after = 0;  // unix seconds: its last
};

// Whose it's said to be.
[[nodiscard]] std::string said_sender(const LeftScript& left);

// Empty unless it's for `machine` and signed over exactly these bytes.
// Whether its sender may is another matter.
[[nodiscard]] std::optional<ScriptOrder> read_order(std::string_view machine, const LeftScript& left,
                                                    std::span<const std::byte> sealed);

// What this PC signs about its mailbox. Without a key, that it takes nothing.
[[nodiscard]] std::string mailbox_statement(std::string_view machine, std::span<const std::byte> key,
                                            const std::vector<std::string>& languages, std::int64_t now);

// The keys scripts are sealed for, the newest last, and what came with them.
// Times are in unix milliseconds.
class ScriptMailbox {
public:
    struct Key {
        // The public point and the private value, base64.
        std::string                 pair;
        std::int64_t                made = 0;
        std::optional<std::int64_t> replaced;
    };
    struct Kept {
        std::vector<Key> keys;
        // By sender and run: its last second.
        std::map<std::string, std::int64_t> taken;
    };
    struct Opened {
        std::string header;  // JSON
        std::string script;
    };

    // Empty where `json` isn't one.
    [[nodiscard]] static ScriptMailbox parse(std::string_view json);
    [[nodiscard]] std::string          json() const;

    // The public key to seal for now; empty if there's none to be had.
    // `changed` is set when there's something new to save first.
    [[nodiscard]] crypto::Bytes current(std::int64_t now, bool& changed);
    // With whichever key it's for.
    [[nodiscard]] std::optional<Opened> open(std::string_view machine, const ScriptOrder& order,
                                             std::span<const std::byte> sealed) const;

    [[nodiscard]] bool was_taken(const ScriptOrder& order) const;
    void               take(const ScriptOrder& order);

private:
    Kept kept_;
};

}  // namespace hawk::service
