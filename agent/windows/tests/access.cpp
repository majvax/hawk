// What a machine makes of its fleet's list (service/access.hpp), as
// agent/linux/src/access.rs's own tests have it.

#include "home.hpp"

#include "service/access.hpp"
#include "service/may.hpp"

#include <windows.h>

#include <array>
#include <cstdio>
#include <filesystem>
#include <format>
#include <fstream>
#include <iterator>
#include <string>
#include <string_view>

namespace {

namespace fs = std::filesystem;
namespace may = hawk::service::may;
using hawk::service::Access;
using hawk::service::Permissions;
using hawk::service::Takes;
using hawk::test::Account;
using hawk::test::Home;

constexpr auto kNow = hawk::test::kHomeNow;

int failures = 0;

void check(bool ok, const std::string& what) {
    std::printf("%s %s\n", ok ? "ok    " : "FAILED", what.c_str());
    failures += ok ? 0 : 1;
}

// Why not; empty if they're let in.
std::string why(const Access::Verdict& verdict) {
    return verdict.has_value() ? std::string{} : verdict.error();
}

bool refuses(const Access::Verdict& verdict, std::string_view because) {
    return why(verdict).contains(because);
}

bool is(const std::optional<std::string>& ended, std::string_view because) {
    return ended.has_value() && ended->contains(because);
}

void what_the_list_says() {
    Home    home;
    Account guest;
    const auto owner = home.access.who(home.owner.name, kNow);
    check(owner.has_value() && owner->owner && owner->may_as(may::terminal, hawk::service::As::system()) && owner->may(may::watch) &&
              owner->permissions.to_string() == "*,*@*",
          "the owner may do everything");
    check(refuses(home.access.admit(guest.name, 0, kNow), "don't have access"), "a stranger, nothing");

    check(home.share(guest, "screen.watch,terminal.open@user"), "a share");
    const auto who = home.access.admit(guest.name, 0, kNow);
    check(who.has_value() && !who->owner && !who->once && who->may(may::watch) && !who->may(may::control) &&
              who->may_as(may::terminal, {}) && !who->may_as(may::terminal, hawk::service::As::system()),
          "is what it has ticks for");
    check(who.has_value() && may::has_shells(who->permissions) && !may::has_files(who->permissions) &&
              !may::has_health(who->permissions) && who->permissions.to_string() == "screen.watch,terminal.open@user",
          "and which channels it opens");
    if (!who.has_value()) {
        return;
    }

    home.share(guest, "screen.watch");
    check(!home.access.ended(*who, may::watch, kNow).has_value(), "with something taken away, the rest stays");
    check(is(home.access.ended(*who, "terminal.open@user", kNow), "may not do this"), "and that ends");
    home.unshare(guest);
    check(is(home.access.ended(*who, may::watch, kNow), "don't have access"), "then all of it");

    home.change("remove-machine", {{"id", "m1"}});
    check(refuses(home.access.who(home.owner.name, kNow), "isn't in its fleet"), "a machine taken out lets nobody in");
    home.change("add-machine", {{"id", "m1"}, {"key", guest.name}, {"into", "home"}});
    check(refuses(home.access.who(home.owner.name, kNow), "isn't in its fleet"), "nor one that's there under another key");
}

void when_it_says() {
    Home    home;
    Account guest;
    home.share(guest, "screen.watch", {{"from", "1800000000"}, {"until", "1800000009"}});
    const auto who = home.access.admit(guest.name, 0, kNow);
    check(who.has_value() && refuses(home.access.who(guest.name, kNow - 1), "don't have access"), "access starts when it says");
    check(who.has_value() && !home.access.ended(*who, may::watch, kNow + 8).has_value() &&
              home.access.ended(*who, may::watch, kNow + 9).has_value(),
          "and ends then too");
}

void what_follows() {
    Home       home;
    Account    guest;
    Account    stranger;
    const auto forged = home.sign("remove-machine", {{"id", "m1"}}, &stranger);
    const auto before = home.changes;
    home.share(guest, "screen.watch");
    home.access.take(before);
    home.access.take({forged});
    check(home.access.number() == 3 && home.access.who(guest.name, kNow).has_value(), "it doesn't go back, or by a stranger's word");
    home.access.take({home.changes[2], home.sign("rename-fleet", {{"id", "home"}, {"name", "Ours"}})});
    check(home.access.number() == 4, "the one it had is passed over");
}

void held_back(const fs::path& folder) {
    Home    home(folder);
    Account guest;
    home.share(guest, "screen.watch");
    const auto inside = home.access.admit(guest.name, 0, kNow);
    check(refuses(home.access.admit(guest.name, 99, kNow), "newest changes") && home.access.who(guest.name, kNow).has_value(),
          "a guest who says there's more only holds up themselves");
    const auto change = home.sign("rename-fleet", {{"id", "home"}, {"name", "Ours"}});
    check(refuses(home.access.admit(home.owner.name, 4, kNow), "newest changes") &&
              refuses(home.access.admit(guest.name, 0, kNow), "newest changes") && inside.has_value() &&
              is(home.access.ended(*inside, may::watch, kNow), "newest changes"),
          "the owner's word holds up everyone");

    Access     again(folder, true);
    const auto opened = again.open("m1", home.machine.name);
    check(opened.has_value() && again.number() == 3, "it's kept: " + (opened.has_value() ? "all of it" : opened.error()));
    check(refuses(again.admit(guest.name, 0, kNow), "newest changes"), "after a restart too");
    again.take({change});
    check(again.admit(guest.name, 4, kNow).has_value(), "until it's here");
}

void one_visit(const fs::path& folder) {
    Home    home(folder);
    Account guest;
    home.share(guest, "screen.watch", {{"once", "1"}});
    const auto who = home.access.admit(guest.name, 0, kNow);
    check(who.has_value() && who->once, "a share for one visit");
    if (!who.has_value()) {
        return;
    }
    home.access.left(*who, kNow);
    check(home.access.who(guest.name, kNow + 60).has_value(), "a dropped connection may come back");
    home.access.left(*who, kNow + 30);
    check(refuses(home.access.who(guest.name, kNow + 61), "don't have access"), "it was used the first time");
    Access again(folder, true);
    check(again.open("m1", home.machine.name).has_value() && refuses(again.who(guest.name, kNow + 61), "don't have access"),
          "after a restart too");
    check(!home.access.ended(*who, may::watch, kNow + 500).has_value(), "who's still here stays until they leave");
    home.share(guest, "screen.watch", {{"once", "1"}});
    check(home.access.who(guest.name, kNow + 500).has_value(), "shared again, it's one more");
}

void what_is_kept(const fs::path& folder) {
    Home    home(folder);
    Account guest;
    home.share(guest, "screen.watch");
    const auto path = folder / "fleet.jsonl";
    const auto size = fs::file_size(path);
    {
        // Cut off halfway, and then written on.
        std::ofstream file(path, std::ios::binary | std::ios::app);
        file << R"({"statement":"hawk-fl)" << "\n{}\n";
    }
    Access again(folder, true);
    check(again.open("m1", home.machine.name).has_value() && again.number() == 3 && fs::file_size(path) == size,
          "what doesn't hold up is dropped, and the rest stands");
    again.take({home.sign("rename-fleet", {{"id", "home"}, {"name", "Ours"}})});
    Access third(folder, true);
    check(third.open("m1", home.machine.name).has_value() && third.number() == 4, "and it goes on from there");

    std::ofstream(folder / "access.json", std::ios::binary) << "{";
    Access careful(folder, true);
    check(!careful.open("m1", home.machine.name).has_value() &&
              refuses(careful.who(home.owner.name, kNow), "enroll it again"),
          "damaged notes let nobody in: a used share could be hiding");
    fs::remove(folder / "access.json");
    fs::remove(path);
    check(!careful.open("m1", home.machine.name).has_value() && careful.number() == 0, "nor does no list at all");
}

constexpr auto kAtOnce = hawk::service::Terms{.access = Takes::now, .looser = Takes::here, .wait = 100};

void what_waits() {
    Home    home;
    Account guest;
    home.access.go_by({.access = Takes::later, .looser = Takes::here, .wait = 100});
    home.share(guest, "screen.watch");
    check(refuses(home.access.who(guest.name, kNow + 99), "waits a while") && home.access.who(home.owner.name, kNow).has_value(),
          "what's new waits, but for the owner");
    const auto waiting = home.access.waiting();
    check(waiting.size() == 1 && waiting[0].number == 3 && waiting[0].until == kNow + 100 && waiting[0].by == "o@example.com" &&
              waiting[0].people == std::vector<std::string>{"g@example.com"} && waiting[0].settings.empty(),
          "and it says so");
    check(!home.access.settle(kNow + 99) && home.access.settle(kNow + 100) && home.access.waiting().empty(), "until it has");
    const auto who = home.access.who(guest.name, kNow + 100);
    check(who.has_value(), "then it counts");
    if (!who.has_value()) {
        return;
    }
    home.share(guest, "screen.watch,terminal.open@user");
    const auto some = home.access.again(*who, kNow + 1);
    check(some.has_value() && some->may(may::watch) && !some->may_as(may::terminal, {}), "more of it waits, with the rest there");
    const auto all = home.access.who(guest.name, kNow + 100);
    check(all.has_value() && all->may_as(may::terminal, {}) && home.access.settle(kNow + 100), "for as long");
    home.share(guest, "power.lock");
    home.share(guest, "screen.watch");
    check(refuses(home.access.who(guest.name, kNow), "waits a while") && home.access.waiting().size() == 2,
          "taken away it's gone, and given back it's new");

    // Out of the fleet, and in again.
    check(home.access.settle(kNow + 100) && home.access.who(guest.name, kNow).has_value(), "that's over too");
    home.change("remove-machine", {{"id", "m1"}});
    home.change("add-machine", {{"id", "m1"}, {"key", home.machine.name}, {"into", "home"}});
    check(home.access.who(home.owner.name, kNow).has_value() && !home.access.who(guest.name, kNow).has_value(),
          "so is everything once the machine was gone");

    // A clock that's far behind isn't done waiting once it's right.
    home.changes.push_back(home.sign("group", {{"id", "g"}, {"name", "Us"}, {"permissions", "screen.watch"}, {"covers", "fleet:home"}}));
    home.changes.push_back(home.sign("put", {{"group", "g"}, {"person", guest.name}, {"address", "g@example.com"}, {"from", "-"}, {"until", "-"}}));
    home.access.settle(kNow + 100);
    home.access.take({home.changes.end() - 2, home.changes.end()}, {}, 5);
    check(home.access.waiting().size() == 1 && home.access.waiting()[0].until == kNow - 1000 + 100, "by the fleet's own time then");
}

// Hands the fleet to `next`, who takes it.
void hand_over(Home& home, const Account& next, const std::string& stays) {
    check(home.change("offer", {{"person", next.name}, {"address", "n@example.com"}, {"stays", stays}}), "it's held out");
    home.changes.push_back(home.sign("take-over", {}, &next));
    home.access.take({home.changes.back()}, {}, kNow);
}

void a_new_owner() {
    Home    home;
    Account next;
    home.access.go_by({.access = Takes::later, .looser = Takes::here, .wait = 100});
    home.share(next, "screen.watch");
    home.access.settle(kNow + 100);
    hand_over(home, next, "were");
    const auto soon = home.access.who(next.name, kNow + 99);
    check(soon.has_value() && !soon->owner && soon->may(may::watch) && !soon->may(may::control),
          "a new owner is somebody new, with what they had");
    const auto was = home.access.who(home.owner.name, kNow);
    check(was.has_value() && !was->owner && was->may(may::control) && was->may_as(may::terminal, hawk::service::As::system()),
          "whoever had it stays, as was said");
    const auto then = home.access.who(next.name, kNow + 100);
    check(then.has_value() && then->owner && then->may_as(may::terminal, hawk::service::As::system()), "then it's theirs");
}

void whoever_had_it(const fs::path& folder) {
    Home    home(folder);
    Account next;
    check(refuses(home.access.admit(home.owner.name, 1'000'000, kNow), "newest changes"), "an owner says what there is");
    hand_over(home, next, "");
    check(home.access.admit(next.name, 0, kNow).has_value() && refuses(home.access.who(home.owner.name, kNow), "don't have access"),
          "and holds nobody up once it isn't theirs");
    Access again(folder, true);
    check(again.open("m1", home.machine.name).has_value() && again.who(next.name, kNow).has_value(), "nor after a restart");
}

void a_visit_that_waits() {
    Home    home;
    Account guest;
    home.access.go_by({.access = Takes::later, .looser = Takes::here, .wait = 100});
    home.share(guest, "screen.watch", {{"once", "1"}});
    auto who = home.access.who(guest.name, kNow + 100);
    check(!home.access.who(guest.name, kNow).has_value() && who.has_value() && who->once && home.access.settle(kNow + 100),
          "a visit waits too");
    home.share(guest, "screen.watch");
    who = home.access.again(*who, kNow + 1);
    check(who.has_value() && who->once, "for good from when that has waited: until then it's the visit");
    if (!who.has_value()) {
        return;
    }
    home.access.left(*who, kNow + 1);
    check(refuses(home.access.who(guest.name, kNow + 99), "waits a while") && home.access.who(guest.name, kNow + 100).has_value(),
          "which is over once they left");
}

void after_a_restart(const fs::path& folder) {
    constexpr hawk::service::Terms kWait{.access = Takes::later, .looser = Takes::later, .wait = 100};
    Home    home(folder);
    Account guest;
    home.access.go_by(kWait);
    home.change("rename-fleet", {{"id", "home"}, {"name", "Ours"}});
    home.share(guest, "screen.watch");
    home.change("settings", {{"id", "home"}, {"settings", "+shell.enabled=true,+files.enabled=true"}});
    {
        Access again(folder, true);
        again.go_by(kWait);
        check(again.open("m1", home.machine.name).has_value() && refuses(again.who(guest.name, kNow + 99), "waits a while") &&
                  again.who(guest.name, kNow + 100).has_value(),
              "it still waits after a restart");
        check(again.above(kNow + 99).fresh.size() == 2 && again.above(kNow + 100).fresh.empty(), "settings too");
        check(again.waiting().size() == 2 && again.waiting()[1].settings == "+files.enabled=true,+shell.enabled=true", "as they're said");
    }
    // Without its last line.
    const auto    path = folder / "fleet.jsonl";
    std::ifstream file(path, std::ios::binary);
    std::string   text{std::istreambuf_iterator<char>(file), std::istreambuf_iterator<char>()};
    file.close();
    text.resize(text.rfind('\n', text.size() - 2) + 1);
    std::ofstream(path, std::ios::binary) << text;
    Access again(folder, true);
    again.go_by(kWait);
    check(again.open("m1", home.machine.name).has_value() && again.waiting().size() == 1 && again.above(kNow).fleets.size() == 1,
          "what wasn't kept whole isn't there yet");
    again.take({home.changes.back()}, {}, kNow + 50);
    check(again.above(kNow + 149).fresh.size() == 2 && again.above(kNow + 150).fresh.empty(), "and is new once it is");
}

void someone_accepts(const fs::path& folder) {
    Home       home(folder);
    Account    guest;
    Account    other;
    const auto accept = [&](std::string_view said) { std::ofstream(folder / "accepted", std::ios::binary) << said; };
    home.access.go_by({.access = Takes::here, .looser = Takes::here, .wait = 100});
    home.share(guest, "screen.watch");
    home.share(other, "screen.watch");
    check(refuses(home.access.who(guest.name, kNow + 1'000'000), "has to accept") && !home.access.settle(kNow + 1'000'000) &&
              !home.access.waiting()[0].until.has_value(),
          "someone here has to accept it");
    accept("no number");
    check(!home.access.settle(kNow) && !fs::exists(folder / "accepted"), "in so many words");
    accept("3");
    check(home.access.settle(kNow) && home.access.who(guest.name, kNow).has_value() &&
              refuses(home.access.who(other.name, kNow), "has to accept") && !fs::exists(folder / "accepted"),
          "up to where they saw it, once");
    home.access.go_by(kAtOnce);
    check(home.access.settle(kNow) && home.access.who(other.name, kNow).has_value(), "or not, once it's told not to wait");
}

}  // namespace

int main() {
    std::array<wchar_t, MAX_PATH> temporary{};
    GetTempPathW(static_cast<DWORD>(temporary.size()), temporary.data());
    const fs::path place = fs::path(temporary.data()) / std::format("hawk-access-{}", GetCurrentProcessId());
    what_the_list_says();
    when_it_says();
    what_follows();
    held_back(place / "held");
    one_visit(place / "visit");
    what_is_kept(place / "kept");
    what_waits();
    a_new_owner();
    whoever_had_it(place / "owner");
    a_visit_that_waits();
    after_a_restart(place / "waits");
    someone_accepts(place / "accepts");
    std::error_code ignored;
    fs::remove_all(place, ignored);
    std::printf("%d failed\n", failures);
    return failures == 0 ? 0 : 1;
}
