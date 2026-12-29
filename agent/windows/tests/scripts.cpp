// Runs scripts for viewers that aren't there (service/scripts.hpp), as
// agent/linux/src/scripts.rs's own tests do. As whoever runs this, on this PC.

#include "home.hpp"

#include "service/crypto.hpp"
#include "service/schedule.hpp"
#include "service/scripts.hpp"
#include "service/waiting.hpp"

#include <windows.h>

#include <glaze/glaze.hpp>

#include <algorithm>
#include <array>
#include <atomic>
#include <cstdlib>
#include <chrono>
#include <condition_variable>
#include <cstdio>
#include <format>
#include <fstream>
#include <iterator>
#include <map>
#include <mutex>
#include <span>
#include <string>
#include <string_view>
#include <vector>

namespace {

namespace fs = std::filesystem;
namespace op = hawk::service::script_op;
namespace crypto = hawk::crypto;
using hawk::service::ChannelMessage;
using hawk::service::Scripts;
using hawk::service::Admission;
using hawk::test::Account;
using hawk::test::Home;

int failures = 0;

void check(bool ok, const std::string& what) {
    std::printf("%s %s\n", ok ? "ok    " : "FAILED", what.c_str());
    std::fflush(stdout);
    failures += ok ? 0 : 1;
}

bool has(const std::string& text, std::string_view part) {
    return text.find(part) != std::string::npos;
}

constexpr std::uint64_t kOwner = 0;
constexpr std::uint64_t kShare = 1;
constexpr std::uint64_t kOnce = 2;  // a share for one visit
constexpr std::uint64_t kPlanner = 3;  // one who may schedule, too
constexpr std::uint64_t kLooker = 4;  // one who may only watch
constexpr std::uint64_t kGone = 9;

// Whose PC this is, and whom it's shared with.
struct Household {
    Home    home;
    Account share;
    Account once;
    Account planner;
    Account looker;

    Household() {
        home.share(share, "scripts.run@user");
        home.share(once, "scripts.run@user", {{"once", "1"}});
        home.share(planner, "scripts.run@user,scripts.schedule");
        home.share(looker, "screen.watch");
    }

    [[nodiscard]] std::optional<Admission> who(std::uint64_t viewer) const {
        const auto admitted = [&](const Account& account) {
            const auto who = home.access.who(account.name);
            return who.has_value() ? std::optional(*who) : std::nullopt;
        };
        switch (viewer) {
            case kOwner:
                return admitted(home.owner);
            case kShare:
                return admitted(share);
            case kOnce:
                return admitted(once);
            case kPlanner:
                return admitted(planner);
            case kLooker:
                return admitted(looker);
            default:
                return std::nullopt;
        }
    }
};

Household& household() {
    static Household one;
    return one;
}

// This PC's viewers, and what they've been told.
struct Desk {
    fs::path                folder;
    std::mutex              mutex;
    std::condition_variable told;
    std::map<std::pair<std::uint64_t, std::string>, std::string> states;
    std::map<std::pair<std::uint64_t, std::string>, std::string> outputs;
    std::map<std::pair<std::uint64_t, std::string>, std::string> errors;
    std::map<std::string, std::string> schedules;  // by what was asked
    std::string             text;
    std::string             listed;
    std::vector<std::string> copies;  // left on the relay
    bool                    acknowledges = true;
    Scripts*                scripts = nullptr;

    static std::string id_of(const std::string& header) {
        const auto from = header.find("\"id\":\"") + 6;
        return header.substr(from, header.find('"', from) - from);
    }

    void send(std::uint64_t viewer, const ChannelMessage& message) {
        const std::string   id = id_of(message.header);
        const std::string   data(reinterpret_cast<const char*>(message.data.data()), message.data.size());
        std::uint64_t       received = 0;
        {
            const std::lock_guard lock(mutex);
            if (message.op == op::state) {
                states[{viewer, id}] = message.header;
            } else if (message.op == op::output) {
                outputs[{viewer, id}] += data;
                const auto offset = message.header.find("\"offset\":") + 9;
                received = std::stoull(message.header.substr(offset)) + data.size();
            } else if (message.op == op::error) {
                errors[{viewer, id}] = message.header;
            } else if (message.op == op::listed) {
                listed += data;
            } else if (message.op == op::scheduled) {
                schedules[id] = data;
            } else if (message.op == op::text) {
                text += data;
            }
        }
        told.notify_all();
        if (received > 0 && acknowledges) {
            ask(viewer, op::ack, std::format(R"({{"id":"{}","received":{}}})", id, received));
        }
    }

    void ask(std::uint64_t viewer, std::uint8_t what, std::string header, std::string_view data = {}) const {
        const auto     bytes = std::as_bytes(std::span(data));
        ChannelMessage message{.op = what, .header = std::move(header), .data = {}};
        message.data.assign(bytes.begin(), bytes.end());
        scripts->handle(viewer, std::move(message));
    }

    void run(std::uint64_t viewer, const std::string& id, const std::string& language, const std::string& script,
             const std::string& more = "") const {
        ask(viewer, op::run,
            std::format(R"({{"id":"{}","name":"a test","language":"{}","minutes":1,"length":{}{}}})", id, language,
                        script.size(), more),
            script);
    }

    template <typename Predicate>
    bool wait(Predicate predicate, int seconds = 30) {
        std::unique_lock lock(mutex);
        return told.wait_for(lock, std::chrono::seconds(seconds), predicate);
    }

    // Its last state, once it's `state`.
    std::string until(std::uint64_t viewer, const std::string& id, std::string_view state) {
        const std::string wanted = std::format(R"("state":"{}")", state);
        const bool        came = wait([&] { return has(states[{viewer, id}], wanted); });
        const std::lock_guard lock(mutex);
        return came ? states[{viewer, id}] : std::string{};
    }

    std::string printed(std::uint64_t viewer, const std::string& id) {
        const std::lock_guard lock(mutex);
        return outputs[{viewer, id}];
    }

    std::string refused(std::uint64_t viewer, const std::string& id) {
        wait([&] { return errors.contains({viewer, id}); }, 5);
        const std::lock_guard lock(mutex);
        return errors[{viewer, id}];
    }

    void open(Scripts& opened) {
        scripts = &opened;
        opened.connect({
            .sender = [](std::uint64_t viewer) { return household().who(viewer); },
            .send = [this](std::uint64_t viewer, const ChannelMessage& message) { send(viewer, message); },
            .tell_relay = [this](const std::string& copy) {
                {
                    const std::lock_guard lock(mutex);
                    copies.push_back(copy);
                }
                told.notify_all();
                return true;
            },
        });
    }
};

void batch(Desk& desk) {
    desk.run(kOwner, "hello", "cmd", "echo hello\necho oops 1>&2\ngoto end\necho no\n:end\nexit /b 3\n");
    const auto state = desk.until(kOwner, "hello", "done");
    const auto printed = desk.printed(kOwner, "hello");
    check(has(state, R"("code":3)"), "a batch file's exit code: " + state);
    check(has(printed, "hello") && has(printed, "oops") && !has(printed, "no") && !has(printed, "echo"),
          "what it printed, and errors with it: " + printed);
    check(has(state, R"("mine":true)") && has(state, R"("from":0)"), "whose it is, and where its output starts");

    // Sent twice, it runs once.
    desk.run(kOwner, "hello", "cmd", "echo again\n");
    desk.ask(kOwner, op::watch, R"({"id":"hello","offset":0})");
    Sleep(300);
    check(!has(desk.printed(kOwner, "hello"), "again"), "sent twice, it runs once");
}

void powershell(Desk& desk, const std::string& language) {
    desk.run(kOwner, language, language,
             "# \xC3\xA9t\xC3\xA9\nWrite-Output \"caf\xC3\xA9 $((1..3) -join ',')\"\n"
             "[Console]::Error.WriteLine('it''s wrong')\nexit 7\n");
    const auto state = desk.until(kOwner, language, "done");
    const auto printed = desk.printed(kOwner, language);
    check(has(state, R"("code":7)"), language + "'s exit code: " + state);
    check(has(printed, "caf\xC3\xA9 1,2,3") && has(printed, "it's wrong"), "what it printed, in UTF-8: " + printed);

    desk.run(kOwner, language + "-throws", language, "Write-Output one\nthrow 'no good'\nWrite-Output two\n");
    const auto thrown = desk.until(kOwner, language + "-throws", "done");
    check(has(thrown, R"("code":1)") && has(desk.printed(kOwner, language + "-throws"), "no good") &&
              !has(desk.printed(kOwner, language + "-throws"), "two"),
          "an error that ends it: " + thrown);

    desk.run(kOwner, language + "-broken", language, "if (1 {\n");
    const auto broken = desk.until(kOwner, language + "-broken", "done");
    check(has(broken, R"("code":1)") && !desk.printed(kOwner, language + "-broken").empty(),
          "one that doesn't parse says why: " + desk.printed(kOwner, language + "-broken"));

    desk.run(kOwner, language + "-native", language, "cmd /c exit 5\n");
    check(has(desk.until(kOwner, language + "-native", "done"), R"("code":5)"), "the exit code of the last program");
}

void stopping(Desk& desk) {
    // It starts another, which has to go with it.
    const std::string marker = (desk.folder.parent_path() / "still-here.txt").string();
    desk.run(kOwner, "long", "cmd",
             "echo started\nstart /b cmd /c \"ping -n 4 127.0.0.1 >nul & echo x>" + marker +
                 "\"\nping -n 60 127.0.0.1 >nul\n");
    check(desk.wait([&] { return has(desk.outputs[{kOwner, "long"}], "started"); }), "output comes as it's printed");
    desk.run(kOwner, "next", "cmd", "echo next\n");
    check(!desk.until(kOwner, "next", "waiting").empty(), "the next one waits");
    desk.ask(kOwner, op::stop, R"({"id":"long"})");
    check(!desk.until(kOwner, "long", "stopped").empty(), "it's stopped");
    check(!desk.until(kOwner, "next", "done").empty(), "and the next one runs");
    Sleep(4500);
    check(!fs::exists(marker), "with everything it started");
}

void who_may(Desk& desk) {
    desk.run(kOnce, "once", "cmd", "echo hi\n");
    check(has(desk.refused(kOnce, "once"), "one visit"), "not a share for one visit");
    desk.run(kLooker, "looker", "cmd", "echo hi\n");
    check(has(desk.refused(kLooker, "looker"), "may not run"), "nor one that has no tick for it");
    desk.run(kGone, "gone", "cmd", "echo hi\n");
    desk.run(kOwner, "linux", "shell", "echo hi\n");
    check(has(desk.refused(kOwner, "linux"), "that kind"), "not a kind it doesn't run");
    desk.run(kOwner, "system", "cmd", "echo hi\n", R"(,"account":"system")");
    check(has(desk.refused(kOwner, "system"), "SYSTEM"), "not as SYSTEM unless the config says so");
    desk.ask(kShare, op::watch, R"({"id":"hello","offset":0})");
    check(has(desk.refused(kShare, "hello"), "doesn't have"), "a share doesn't see the owner's");

    desk.run(kShare, "theirs", "cmd", "echo mine\nping -n 60 127.0.0.1 >nul\n");
    desk.until(kShare, "theirs", "running");
    desk.ask(kOwner, op::watch, R"({"id":"theirs","offset":0})");
    check(has(desk.until(kOwner, "theirs", "running"), R"("mine":false)"), "the owner sees a share's");
    household().home.share(household().share, "screen.watch");
    check(has(desk.until(kShare, "theirs", "stopped"), "may not do this"), "which ends with the permission for it");
}

void a_lot(Desk& desk) {
    desk.acknowledges = false;
    desk.run(kOwner, "lots", "cmd", "for /l %%i in (1,1,12000) do echo %%i ........................................\n");
    desk.until(kOwner, "lots", "done");
    const auto behind = desk.printed(kOwner, "lots").size();
    check(behind > 0 && behind <= 160 * 1024, std::format("no more than was asked for: {} bytes", behind));
    desk.acknowledges = true;
    desk.scripts->drop_viewer(kOwner);
    {
        const std::lock_guard lock(desk.mutex);
        desk.outputs.clear();
    }
    desk.ask(kOwner, op::watch, R"({"id":"lots","offset":0})");
    check(desk.wait([&] { return has(desk.outputs[{kOwner, "lots"}], "12000 ..."); }, 10), "the end of it is kept");
    const auto kept = desk.printed(kOwner, "lots").size();
    check(kept == 256 * 1024, std::format("and no more than that: {} bytes", kept));
}

namespace schedule = hawk::service::schedule;
using std::chrono::local_days;
using schedule::Wall;

// "2027-01-31T23:30"
Wall at(std::string_view text) {
    const auto number = [&](std::size_t from, std::size_t length) {
        return std::stoi(std::string(text.substr(from, length)));
    };
    using namespace std::chrono;
    return local_days(year(number(0, 4)) / month(static_cast<unsigned>(number(5, 2))) /
                      day(static_cast<unsigned>(number(8, 2)))) +
           hours(number(11, 2)) + minutes(number(14, 2));
}

std::int64_t utc(std::string_view text) {
    return std::chrono::duration_cast<std::chrono::milliseconds>(at(text).time_since_epoch()).count();
}

schedule::When hours(std::uint32_t hours, std::uint32_t minute) {
    return {.every = "hours", .hours = hours, .days = {}, .minute = minute};
}

schedule::When days(std::vector<std::uint32_t> days, std::uint32_t hour, std::uint32_t minute) {
    return {.every = "days", .days = std::move(days), .hour = hour, .minute = minute};
}

schedule::When month(std::uint32_t day, std::uint32_t hour, std::uint32_t minute) {
    return {.every = "month", .days = {}, .day = day, .hour = hour, .minute = minute};
}

// The examples of agent/linux/src/schedule.rs.
// The value of a field that's text without anything escaped in it.
std::string field(const std::string& json, std::string_view name) {
    const auto wanted = std::format(R"("{}":")", name);
    const auto from = json.find(wanted);
    if (from == std::string::npos) {
        return {};
    }
    return json.substr(from + wanted.size(), json.find('"', from + wanted.size()) - from - wanted.size());
}

void copies(const fs::path& folder) {
    std::array<std::byte, crypto::aes_key_size> key{};
    crypto::random(key);
    const std::string handed =
        std::format(R"(,"copy":{{"key":"{}","sealed":"c2VhbGVk"}})", crypto::base64_encode(key));
    const auto opened = [&](const std::string& copy, std::string_view part) -> std::string {
        const auto sealed = crypto::base64_decode(field(copy, part));
        if (!sealed.has_value() || sealed->size() < crypto::gcm_iv_size) {
            return "nothing";
        }
        const std::string bound = std::string("hawk-result-v1") + '\0' + std::string(part) + '\0' + field(copy, "run");
        const auto all = std::span<const std::byte>(*sealed);
        const auto plain = crypto::AesGcm::create(key)->decrypt(all.first(crypto::gcm_iv_size), all.subspan(crypto::gcm_iv_size),
                                                                std::as_bytes(std::span(bound)));
        return plain.has_value() ? std::string(reinterpret_cast<const char*>(plain->data()), plain->size()) : "sealed";
    };
    Desk desk;
    desk.folder = folder;
    const auto sent = [&](std::size_t count, int seconds) {
        return desk.wait([&] { return desk.copies.size() >= count; }, seconds);
    };
    {
        Scripts scripts({.folder = folder, .as_self = true}, household().home.access);
        desk.open(scripts);
        desk.run(kOwner, "copied", "cmd", "@echo off\necho a copy\nexit /b 3\n", handed);
        desk.run(kOwner, "plain", "cmd", "@echo no copy\n");
        desk.run(kOwner, "broken", "cmd", "@echo no copy\n", R"(,"copy":{"key":"c2hvcnQ=","sealed":""})");
        desk.until(kOwner, "broken", "done");
        check(!sent(1, 2), "nothing is left on the relay before it knows this PC");
        scripts.relay_ready();
        check(sent(1, 5), "and then a copy is");
        check(!sent(2, 2), "once, and only where one was asked for");
        scripts.disconnect();
    }
    {
        Scripts scripts({.folder = folder, .as_self = true}, household().home.access);
        desk.open(scripts);
        scripts.relay_ready();
        check(sent(2, 5), "it's left again until the relay says it has it");
        const std::string copy = desk.copies.back();
        check(field(copy, "type") == "script_result" && field(copy, "to") == household().home.owner.name && field(copy, "run") == "copied" &&
                  field(copy, "key") == "c2VhbGVk",
              "with whom it's for and what it's sealed with");
        check(!has(copy, "a test") && has(opened(copy, "output"), "a copy"), "sealed, it has the output");
        const std::string about = opened(copy, "about");
        check(has(about, R"("code":3)") && has(about, R"("state":"done")") && has(about, R"("from":0)"),
              "and how it went");
        scripts.copied("copied");
        scripts.disconnect();
        desk.open(scripts);
        scripts.relay_ready();
        check(!sent(3, 2), "and not again after that");
        check(!has(desk.copies.back(), crypto::base64_encode(key)), "the key itself never leaves");
        scripts.disconnect();
    }
}

// The time the scripts are told it is.
std::atomic<std::int64_t> pretended{0};

// Leaves a script, sealed and signed as an app does it.
hawk::service::LeftScript leave(const Account& by, const std::string& mailbox_key, const std::string& run,
                                const std::string& script, std::int64_t issued, std::int64_t until,
                                const std::string& more = "") {
    const std::string header = std::format(R"({{"name":"left {}","language":"cmd","minutes":1{}}})", run, more);
    std::string       plain{'\0', '\0', static_cast<char>(header.size() >> 8), static_cast<char>(header.size())};
    plain += header + script;
    const auto    box = crypto::base64_decode(mailbox_key).value();
    const auto    one_off = crypto::ExchangeKey::generate().value();
    crypto::Bytes sealed = one_off.public_key();
    crypto::Bytes both = sealed;
    both.insert(both.end(), box.begin(), box.end());
    const auto key = crypto::hkdf_sha256(one_off.agree(box).value(), crypto::sha256(both), "hawk-waiting-v1", 32);
    std::array<std::byte, crypto::gcm_iv_size> iv{};
    crypto::random(iv);
    const std::string bound = std::string("hawk-waiting-v1") + '\0' + "m1" + '\0' + by.name + '\0' + run;
    const auto        rest = crypto::AesGcm::create(key)->encrypt(iv, std::as_bytes(std::span(plain)),
                                                                  std::as_bytes(std::span(bound)));
    sealed.insert(sealed.end(), iv.begin(), iv.end());
    sealed.insert(sealed.end(), rest.begin(), rest.end());
    return {.run = run,
            .order = by.sign(std::format("hawk-waiting-v1\nmachine=m1\nviewer={}\nrun={}\nhash={}\nissued={}\nnot_after={}",
                                         by.name, run, crypto::base64_encode(crypto::sha256(sealed)), issued, until)),
            .sealed = crypto::base64_encode(sealed)};
}

// What the dashboard sealed (client/tests/vectors.json).
void from_the_dashboard() {
    std::ifstream     file(HAWK_VECTORS, std::ios::binary);
    const std::string json{std::istreambuf_iterator<char>(file), std::istreambuf_iterator<char>()};
    glz::generic      vectors;
    if (glz::read_json(vectors, json)) {
        check(false, "the vectors are there: " HAWK_VECTORS);
        return;
    }
    auto&      waiting = vectors["waiting"];
    const auto text = [&](const char* name) { return waiting[name].get<std::string>(); };
    const auto machine = text("machine");
    const hawk::service::LeftScript left{.run = text("run"),
                                         .order = {.statement = text("statement"), .signature = text("signature")},
                                         .sealed = text("sealed")};
    const auto sealed = crypto::base64_decode(left.sealed).value();
    const auto order = hawk::service::read_order(machine, left, sealed);
    check(order.has_value() && order->viewer == text("viewer") && order->issued == 1'800'000'000'000 &&
              order->not_after == 1'800'086'400,
          "what the dashboard signed holds up");
    check(!hawk::service::read_order("another", left, sealed).has_value() &&
              !hawk::service::read_order(machine, left, std::span(sealed).first(sealed.size() - 1)).has_value(),
          "but not for another machine, or of something else");
    auto pair = crypto::base64_decode(text("mailboxKey")).value();
    pair.erase(pair.begin());
    const auto secret = crypto::base64_decode(text("mailboxPrivate")).value();
    pair.insert(pair.end(), secret.begin(), secret.end());
    auto mailbox = hawk::service::ScriptMailbox::parse(
        std::format(R"({{"keys":[{{"pair":"{}","made":1800000000000}}]}})", crypto::base64_encode(pair)));
    bool       changed = true;
    const auto key = mailbox.current(1'800'000'000'000, changed);
    check(!changed && crypto::base64_encode(key) == text("mailboxKey"), "a key that was kept is the same again");
    const auto opened = order.has_value() ? mailbox.open(machine, *order, sealed) : std::nullopt;
    check(opened.has_value() && opened->script == waiting["left"]["script"].get<std::string>() &&
              has(opened->header, R"("account":"system")") && has(opened->header, waiting["left"]["name"].get<std::string>()),
          "and what it sealed opens");
    check(hawk::service::mailbox_statement(machine, key, {"shell", "powershell"}, 1'800'000'000'000) ==
              waiting["mailbox"]["statement"].get<std::string>(),
          "the mailbox is said as the dashboard reads it");

    constexpr std::int64_t kDay = 24LL * 60 * 60 * 1000;
    const auto             next = mailbox.current(1'800'000'000'000 + 7 * kDay, changed);
    check(changed && next != key && order.has_value() && mailbox.open(machine, *order, sealed).has_value(),
          "another key comes after a week, and the old one still opens");
    mailbox = hawk::service::ScriptMailbox::parse(mailbox.json());
    static_cast<void>(mailbox.current(1'800'000'000'000 + 16 * kDay, changed));
    check(changed && order.has_value() && !mailbox.open(machine, *order, sealed).has_value(), "until it's gone too");
}

void left_here(const fs::path& folder) {
    constexpr std::int64_t kNow = 1'800'000'000'000;
    constexpr std::int64_t kSoon = kNow / 1000 + 3600;
    Home                   home;
    const Account&         owner = home.owner;
    const Account          stranger;
    const Account          runner;  // who may run them, but not leave any
    const Account          friendly;
    home.share(runner, "scripts.run@user");
    home.share(friendly, "scripts.run@user,scripts.wait");
    std::string            key;
    pretended = kNow;
    const auto open = [&](Desk& desk, Scripts& scripts) {
        desk.scripts = &scripts;
        scripts.connect({
            .sender = [&home](std::uint64_t) { return std::optional(home.access.who(home.owner.name).value()); },
            .send = [&desk](std::uint64_t viewer, const ChannelMessage& message) { desk.send(viewer, message); },
            .tell_relay =
                [&desk](const std::string& said) {
                    {
                        const std::lock_guard lock(desk.mutex);
                        desk.copies.push_back(said);
                    }
                    desk.told.notify_all();
                    return true;
                },
            .machine = "m1",
            .sign = [](const std::string&) { return std::string("c2lnbmVk"); },
        });
    };
    // What the relay was told of this run: "taken", why not, or nothing.
    const auto done = [](Desk& desk, const std::string& run, int seconds = 10) -> std::string {
        std::string found;
        desk.wait(
            [&] {
                for (const auto& said : desk.copies) {
                    if (field(said, "type") == "waiting_script_done" && field(said, "run") == run) {
                        found = has(said, "\"problem\":\"") ? field(said, "problem") : "taken";
                    }
                }
                return !found.empty();
            },
            seconds);
        return found;
    };
    const auto how = [](Desk& desk, const std::string& run, std::string_view state) {
        desk.ask(kOwner, op::watch, std::format(R"({{"id":"{}","offset":0}})", run));
        return desk.until(kOwner, run, state);
    };
    const auto clock = [] { return pretended.load(); };
    hawk::service::LeftScript one;
    {
        Desk    desk;
        Scripts scripts({.folder = folder, .as_self = true, .clock = clock}, home.access);
        open(desk, scripts);
        check(!desk.wait([&] { return !desk.copies.empty(); }, 1), "the relay isn't told before it knows this PC");
        scripts.relay_ready();
        desk.wait([&] { return !desk.copies.empty(); }, 5);
        const std::string statement = field(desk.copies.at(0), "statement");
        check(field(desk.copies.at(0), "type") == "mailbox" && has(statement, "machine=m1") && has(statement, "cmd"),
              "where to leave scripts is said, and which kinds");
        const auto from = statement.find("key=") + 4;
        key = statement.substr(from, statement.find('\\', from) - from);

        one = leave(owner, key, "one", "@echo it was left\n", kNow, kSoon);
        auto changed = leave(owner, key, "changed", "@echo no\n", kNow, kSoon);
        changed.sealed = leave(owner, key, "changed", "@echo another\n", kNow, kSoon).sealed;
        scripts.left(leave(owner, key, "ahead", "@echo later\n", kNow + 600'000, kSoon));
        scripts.left(leave(owner, key, "unwanted", "@echo no\n", kNow + 600'000, kSoon));
        scripts.withdrawn("unwanted", owner.name);
        scripts.left(one);
        scripts.left(changed);
        scripts.left(leave(stranger, key, "theirs", "@echo no\n", kNow, kSoon));
        scripts.left(leave(runner, key, "may-not", "@echo no\n", kNow, kSoon));
        scripts.left(leave(friendly, key, "friends", "@echo yes\n", kNow, kSoon));
        scripts.left(leave(owner, key, "late", "@echo no\n", kNow - 7'200'000, kNow / 1000));
        scripts.left(leave(owner, key, "far", "@echo no\n", kNow, kNow / 1000 + 9 * 24 * 3600));
        scripts.left(leave(owner, stranger.name, "sealed", "@echo no\n", kNow, kSoon));
        scripts.left(leave(owner, key, "system", "@echo no\n", kNow, kSoon, R"(,"account":"system")"));
        check(done(desk, "one") == "taken" && !how(desk, "one", "done").empty() &&
                  has(desk.printed(kOwner, "one"), "it was left"),
              "one that was left runs");
        check(done(desk, "changed") == "refused" && done(desk, "theirs") == "refused" && done(desk, "far") == "refused",
              "not one that was changed, a stranger's, or one for too long");
        check(done(desk, "may-not") == "refused" && done(desk, "friends") == "taken", "and of a guest's, who may leave them");
        check(done(desk, "late") == "expired" && done(desk, "sealed") == "unreadable", "nor one that's late, or for another key");
        check(done(desk, "system") == "taken" && has(how(desk, "system", "failed"), "as SYSTEM"),
              "and not as SYSTEM, where that's off, which its sender can read");
        check(done(desk, "ahead", 1).empty(), "one from later waits: the clock may be wrong");
        pretended = kNow + 600'000;
        check(done(desk, "ahead") == "taken" && !how(desk, "ahead", "done").empty(), "until it's right");
        check(done(desk, "unwanted", 1).empty(), "and one that isn't wanted any more is gone");
        scripts.disconnect();
    }
    {
        // Another service, later, that has forgotten the run itself.
        for (const auto& entry : fs::directory_iterator(folder)) {
            if (entry.path().filename() != "mailbox.json") {
                fs::remove(entry.path());
            }
        }
        Desk    desk;
        Scripts scripts({.folder = folder, .as_self = true, .clock = clock}, home.access);
        open(desk, scripts);
        scripts.relay_ready();
        scripts.left(one);
        check(done(desk, "one") == "taken", "handed over again, the relay is told again");
        check(has(desk.copies.at(0), key), "and it's the same key");
        desk.ask(kOwner, op::watch, R"({"id":"one","offset":0})");
        check(has(desk.refused(kOwner, "one"), "doesn't have that run"), "but it doesn't run twice");

        desk.run(kOwner, "long", "cmd", "@ping -n 60 127.0.0.1 >nul\n");
        desk.until(kOwner, "long", "running");
        for (int i = 0; i < 6; ++i) {
            scripts.left(leave(owner, key, std::format("n{}", i), "@echo n\n", kNow, kSoon));
        }
        check(done(desk, "n4") == "taken" && done(desk, "n5", 1).empty(), "five wait here, and the rest on the relay");
        desk.ask(kOwner, op::stop, R"({"id":"long"})");
        check(done(desk, "n5") == "taken" && !how(desk, "n5", "done").empty(), "which come once there's room");
        scripts.disconnect();
    }
}

void the_calendar() {
    struct Example {
        schedule::When   when;
        std::string_view then;
        std::string_view next;
    };
    const std::vector<Example> examples{
        {hours(1, 30), "2027-01-31T23:30", "2027-02-01T00:30"},
        {hours(6, 15), "2027-01-01T06:14", "2027-01-01T06:15"},
        {hours(6, 15), "2027-01-01T18:15", "2027-01-02T00:15"},
        {days({1, 2, 3, 4, 5, 6, 7}, 3, 0), "2027-01-01T03:00", "2027-01-02T03:00"},
        {days({1, 5}, 3, 0), "2027-01-01T02:59", "2027-01-01T03:00"},
        {days({1, 5}, 3, 0), "2027-01-01T03:00", "2027-01-04T03:00"},
        {days({5}, 3, 0), "2027-01-01T03:00", "2027-01-08T03:00"},
        {month(31, 12, 0), "2027-01-31T12:00", "2027-02-28T12:00"},
        {month(31, 12, 0), "2028-01-31T12:00", "2028-02-29T12:00"},
        {month(1, 0, 0), "2027-12-01T00:00", "2028-01-01T00:00"},
    };
    for (const auto& [when, then, next] : examples) {
        check(schedule::after(when, at(then)) == at(next),
              std::format("every {}, after {}: {}", when.every, then, next));
    }
    bool refused = schedule::is_valid(hours(6, 0)) && schedule::is_valid(days({7}, 23, 59));
    for (const auto& wrong : {hours(5, 0), hours(0, 0), hours(24, 0), hours(1, 60), days({}, 1, 0), days({0}, 1, 0),
                              days({8}, 1, 0), days({1}, 24, 0), month(0, 1, 0), month(32, 1, 0)}) {
        refused = refused && !schedule::is_valid(wrong);
    }
    check(refused, "what makes no sense is refused");

    // Windows' name for Paris.
    DYNAMIC_TIME_ZONE_INFORMATION paris{};
    DWORD                         zones = 0;
    while (EnumDynamicTimeZoneInformation(zones, &paris) == ERROR_SUCCESS &&
           std::wstring_view(paris.TimeZoneKeyName) != L"Romance Standard Time") {
        ++zones;
    }
    check(std::wstring_view(paris.TimeZoneKeyName) == L"Romance Standard Time", "Paris's time zone is known");
    const auto night = days({1, 2, 3, 4, 5, 6, 7}, 2, 30);
    check(schedule::next(night, at("2027-03-27T02:30"), &paris) == utc("2027-03-28T01:30"), "in the missing hour");
    check(schedule::next(night, at("2027-10-30T02:30"), &paris) == utc("2027-10-31T00:30"), "in the repeated hour");
    const auto first = schedule::due(night, at("2027-10-30T02:30"), utc("2027-10-31T00:30"), &paris);
    check(first.has_value() && first->at == at("2027-10-31T02:30") && !first->missed, "which comes the first time");
    check(!schedule::due(night, at("2027-10-31T02:30"), utc("2027-10-31T01:30"), &paris).has_value(), "and only then");

    const auto due = [&](std::string_view now) { return schedule::due(hours(1, 0), at("2027-01-01T10:00"), utc(now), &paris); };
    check(!due("2027-01-01T09:59").has_value(), "none before its time");
    check(due("2027-01-01T10:00")->at == at("2027-01-01T11:00") && !due("2027-01-01T10:00")->missed, "one at its time");
    check(due("2027-01-01T10:06")->missed, "one that was missed");
    check(due("2027-01-05T10:30")->at == at("2027-01-05T11:00"), "the last of many");
    check(due("2037-01-05T10:00")->at == at("2037-01-05T11:00"), "and years later");
    check(schedule::run_id("abc", at("2027-01-05T11:00")) == "abc-202701051100", "how a turn is named");
}

std::string every_night(const std::string& id, const std::string& script, const std::string& more = "") {
    return std::format(R"({{"id":"{}","name":"at night","language":"cmd","minutes":1,"length":{},"when":)"
                       R"({{"every":"days","days":[1,2,3,4,5,6,7],"hour":3,"minute":0}}{}}})",
                       id, script.size(), more);
}

void by_itself(const fs::path& folder) {
    Desk desk;
    desk.folder = folder;
    pretended = utc("2027-06-15T12:00");
    const auto options = [&] {
        return hawk::service::ScriptsOptions{.folder = folder, .as_self = true, .clock = [] { return pretended.load(); }};
    };
    const auto asked = [&](std::uint8_t what, const std::string& id, std::string header, std::string_view data = {}) {
        {
            const std::lock_guard lock(desk.mutex);
            desk.schedules.erase(id);
        }
        desk.ask(kOwner, what, std::move(header), data);
        desk.wait([&] { return desk.schedules.contains(id); }, 5);
        const std::lock_guard lock(desk.mutex);
        return desk.schedules[id];
    };
    const auto next_of = [](const std::string& shown) {
        const auto found = shown.find("\"next\":");
        return found == std::string::npos ? 0 : std::strtoll(shown.c_str() + found + 7, nullptr, 10);
    };
    const std::string script = "echo by itself\nexit /b 4\n";
    std::string       run;
    {
        Scripts scripts(options(), household().home.access);
        desk.open(scripts);
        desk.ask(kShare, op::schedule, every_night("theirs", script), script);
        check(has(desk.refused(kShare, "theirs"), "may not schedule"), "who may not can't schedule");
        desk.ask(kOwner, op::schedule, every_night("system", script, R"(,"account":"system")"), script);
        check(has(desk.refused(kOwner, "system"), "SYSTEM"), "nor the owner as SYSTEM, unless the config says so");

        const auto set = asked(op::schedule, "night", every_night("night", script), script);
        const auto next = next_of(set);
        check(next > pretended && next <= pretended + 25LL * 60 * 60 * 1000 && !has(set, "latest"), "it's set: " + set);
        run = schedule::run_id("night", schedule::wall(next));
        check(run.ends_with("0300"), "for three at night, here: " + run);
        pretended = next;
        // Over on the page, once it's there to be found.
        bool ran = false;
        for (int i = 0; i < 100 && !ran; ++i) {
            Sleep(100);
            ran = has(asked(op::schedules, "all", R"({"id":"all"})"), R"("state":"done")");
        }
        const auto all = asked(op::schedules, "all", R"({"id":"all"})");
        check(ran && has(all, R"("code":4)") && has(all, run) && next_of(all) > next, "it ran at its time: " + all);
        desk.ask(kOwner, op::watch, std::format(R"({{"id":"{}","offset":0}})", run));
        check(!desk.until(kOwner, run, "done").empty() && has(desk.printed(kOwner, run), "by itself"), "and is read");
        desk.ask(kOwner, op::script, R"({"id":"night"})");
        check(desk.wait([&] { return desk.text == script; }, 5), "its script can be read");
        // One that isn't made up for, and one that's paused.
        asked(op::schedule, "strict", every_night("strict", script), script);
        asked(op::schedule, "makes-up", every_night("makes-up", script, R"(,"catch_up":true)"), script);
        asked(op::schedule, "paused", every_night("paused", script, R"(,"catch_up":true)"), script);
        const auto paused = asked(op::pause, "paused", R"({"id":"paused","paused":true})");
        check(has(paused, R"("paused":true)") && next_of(paused) == 0, "one is paused: " + paused);
        asked(op::unschedule, "night", R"({"id":"night"})");
        scripts.disconnect();
    }
    // Off for three days, and back in the afternoon.
    pretended = pretended + (3LL * 24 + 11) * 60 * 60 * 1000;
    {
        Scripts scripts(options(), household().home.access);
        desk.open(scripts);
        bool ran = false;
        for (int i = 0; i < 100 && !ran; ++i) {
            Sleep(100);
            const std::string all = asked(op::schedules, "all", R"({"id":"all"})");
            ran = has(all, R"("state":"done")");
        }
        Sleep(1500);
        desk.listed.clear();
        desk.ask(kOwner, op::runs, R"({"id":"list"})");
        desk.wait([&] { return !desk.listed.empty(); }, 5);
        const auto count = [&](std::string_view part) {
            int found = 0;
            for (auto from = desk.listed.find(part); from != std::string::npos; from = desk.listed.find(part, from + 1)) {
                ++found;
            }
            return found;
        };
        check(ran && count(R"("schedule":"makes-up")") == 1, "one missed is made up for, once");
        check(count(R"("schedule":"strict")") == 0 && count(R"("schedule":"paused")") == 0, "and the others aren't");
        check(count(R"("schedule":"night")") == 1, "one that's removed is gone, and its run is still there");
        scripts.disconnect();
    }
}

void a_guests_schedules(const fs::path& folder) {
    Desk desk;
    desk.folder = folder;
    pretended = utc("2027-06-15T12:00");
    Scripts scripts({.folder = folder, .as_self = true, .clock = [] { return pretended.load(); }}, household().home.access);
    desk.open(scripts);
    const auto asked = [&](std::uint64_t viewer, std::uint8_t what, const std::string& id, std::string header,
                           std::string_view data = {}) {
        {
            const std::lock_guard lock(desk.mutex);
            desk.schedules.erase(id);
        }
        desk.ask(viewer, what, std::move(header), data);
        desk.wait([&] { return desk.schedules.contains(id); }, 5);
        const std::lock_guard lock(desk.mutex);
        return desk.schedules[id];
    };
    const std::string script = "echo hi\n";
    asked(kOwner, op::schedule, "owners", every_night("owners", script), script);
    const auto set = asked(kPlanner, op::schedule, "guests", every_night("guests", script), script);
    const auto owner_sees = asked(kOwner, op::schedules, "all", R"({"id":"all"})");
    const auto guest_sees = asked(kPlanner, op::schedules, "all", R"({"id":"all"})");
    check(has(owner_sees, "\"owners\"") && has(owner_sees, "\"guests\"") && has(guest_sees, "\"guests\"") &&
              !has(guest_sees, "\"owners\""),
          "the owner has everyone's schedules, a guest their own");
    desk.ask(kPlanner, op::pause, R"({"id":"owners","paused":true})");
    const bool paused = desk.refused(kPlanner, "owners").empty();
    desk.errors.clear();
    desk.ask(kPlanner, op::schedule, every_night("owners", script), script);
    check(!paused && !desk.refused(kPlanner, "owners").empty(), "and can't change or replace the owner's");
    asked(kPlanner, op::unschedule, "owners", R"({"id":"owners"})");

    household().home.share(household().planner, "scripts.run@user");
    pretended = std::strtoll(set.c_str() + set.find("\"next\":") + 7, nullptr, 10);
    bool ran = false;
    for (int i = 0; i < 100 && !ran; ++i) {
        Sleep(100);
        ran = has(asked(kOwner, op::schedules, "all", R"({"id":"all"})"), R"("state":"done")");
    }
    Sleep(1000);
    desk.ask(kOwner, op::runs, R"({"id":"list"})");
    desk.wait([&] { return !desk.listed.empty(); }, 5);
    check(ran && has(desk.listed, R"("schedule":"owners")") && !has(desk.listed, R"("schedule":"guests")"),
          "one doesn't run once its author may not have it");
    scripts.disconnect();
}

}  // namespace

int main() {
    std::array<wchar_t, MAX_PATH> temporary{};
    GetTempPathW(static_cast<DWORD>(temporary.size()), temporary.data());
    const fs::path place = fs::path(temporary.data()) / std::format("hawk-scripts-{}", GetCurrentProcessId());
    fs::create_directories(place);
    const auto started = std::chrono::steady_clock::now();

    Desk desk;
    desk.folder = place / "scripts";
    const auto languages = hawk::service::script_languages();
    // Wine has one that does nothing.
    const bool wine = GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "wine_get_version") != nullptr;
    {
        Scripts scripts({.folder = desk.folder, .as_self = true}, household().home.access);
        desk.open(scripts);
        batch(desk);
        check(wine || std::ranges::find(languages, "powershell") != languages.end(), "PowerShell is found");
        for (const auto& language : languages) {
            if (language != "cmd" && !wine) {
                powershell(desk, language);
            }
        }
        stopping(desk);
        who_may(desk);
        a_lot(desk);
        for (const auto& entry : fs::directory_iterator(desk.folder)) {
            check(!entry.is_directory(), "no script is left behind");
        }
        desk.run(kOwner, "cut-short", "cmd", "echo started\nping -n 60 127.0.0.1 >nul\n");
        desk.wait([&] { return has(desk.outputs[{kOwner, "cut-short"}], "started"); });
        scripts.disconnect();
    }
    {
        // Another service, later.
        Scripts scripts({.folder = desk.folder, .as_self = true}, household().home.access);
        desk.open(scripts);
        desk.ask(kOwner, op::watch, R"({"id":"cut-short","offset":0})");
        check(!desk.until(kOwner, "cut-short", "interrupted").empty(), "one that was running was interrupted");
        desk.ask(kOwner, op::watch, R"({"id":"hello","offset":0})");
        check(has(desk.until(kOwner, "hello", "done"), R"("code":3)"), "and the rest are remembered");
        desk.ask(kOwner, op::runs, R"({"id":"list"})");
        check(desk.wait([&] { return has(desk.listed, "\"hello\"") && has(desk.listed, "\"theirs\""); }, 5), "and listed");
        scripts.disconnect();
    }
    copies(place / "copies");
    from_the_dashboard();
    left_here(place / "left");
    the_calendar();
    by_itself(place / "scheduled");
    a_guests_schedules(place / "guests");
    std::error_code ignored;
    fs::remove_all(place, ignored);
    const auto took = std::chrono::duration_cast<std::chrono::seconds>(std::chrono::steady_clock::now() - started);
    std::printf("%d failed, in %lld s\n", failures, static_cast<long long>(took.count()));
    return failures == 0 ? 0 : 1;
}
