// Holds readings against rules (service/alerts.hpp), as agent/linux/src/alerts.rs's
// own tests do.

#include "service/alerts.hpp"

#include <cstdio>
#include <string>

namespace {

using hawk::service::AlertReading;
using hawk::service::Alerts;

int failures = 0;

void check(bool ok, const std::string& what) {
    std::printf("%s %s\n", ok ? "ok    " : "FAILED", what.c_str());
    failures += ok ? 0 : 1;
}

bool has(const std::string& text, const std::string& part) {
    return text.find(part) != std::string::npos;
}

AlertReading cpu(double load) {
    return {.cpu = load};
}

AlertReading disk(double free) {
    return {.disk = {{"C:", free}}};
}

void it_takes_a_while() {
    std::string saved;
    Alerts      alerts("", [&](const std::string& json) { saved = json; });
    check(!alerts.set(R"j({"rules":{"cpu":{"enabled":true,"limit":90,"seconds":60,"tell":["mail"]}}})j"), "rules are taken");
    alerts.look(cpu(95), 0, 1);
    alerts.look(cpu(85), 30'000, 2);
    alerts.look(cpu(95), 31'000, 3);
    alerts.look(cpu(95), 90'999, 4);
    check(!alerts.waiting(), "a moment under the limit starts the wait again");
    alerts.look(cpu(96), 91'000, 5);
    check(alerts.waiting().value_or("") ==
              R"j({"type":"alert","t":5,"over":false,"ways":[{"id":"mail","text":"CPU over 90% (now 96%)"}]})j",
          "then it's told");
    alerts.told();
    alerts.look(cpu(96), 200'000, 6);
    alerts.look(cpu(85), 201'000, 7);
    alerts.look(cpu(85), 300'000, 8);
    check(!alerts.waiting(), "once, and just under the limit isn't over");
    alerts.look(cpu(80), 301'000, 9);
    alerts.look(cpu(80), 311'000, 10);
    check(has(alerts.waiting().value_or(""), R"j("over":true,"ways":[{"id":"mail","text":"CPU back under 90%"}])j"),
          "well under it is");
    const auto shown = alerts.shown();
    check(shown.find("CPU back") < shown.find("CPU over"), "newest first");
}

void a_discreet_way() {
    Alerts alerts("", [](const std::string&) {});
    check(!alerts.set(R"j({"rules":{"disk":{"enabled":true,"limit":10,"tell":["mail","hook"]},"discreet":["mail"],)j"
                      R"j("over":false}})j"),
          "rules with some left out are taken");
    alerts.look(disk(4.2), 0, 7);
    check(has(alerts.waiting().value_or(""), R"j("ways":[{"id":"mail"},{"id":"hook","text":"C: has 4% free (under 10%)"}])j"),
          "a discreet way isn't told what");
    alerts.told();
    alerts.look(disk(50), 1000, 8);
    alerts.look(disk(50), 11'000, 9);
    check(!alerts.waiting() && has(alerts.shown(), "Every drive has 10% free again"), "that it's over is only written down");
}

void a_restart() {
    std::string saved;
    const auto  save = [&](const std::string& json) { saved = json; };
    Alerts      before("", save);
    check(!before.set(R"j({"rules":{"disk":{"enabled":true,"limit":10,"tell":["mail"]}}})j"), "rules are taken");
    before.look(disk(4), 0, 7);
    Alerts after(saved, save);
    check(after.shown() == before.shown() && after.waiting() == before.waiting(), "a restart keeps everything");
    after.told();
    after.look(disk(4), 0, 8);
    check(!after.waiting(), "and it's still the same alert");
    after.forget();
    check(!has(saved, "mail") && has(Alerts(saved, save).shown(), R"j("log":[],"active":[])j"), "a new owner starts afresh");
    check(has(Alerts("{broken", save).shown(), R"j("active":[])j"), "a broken file is as none");
}

void nonsense() {
    Alerts     alerts("", [](const std::string&) {});
    const auto before = alerts.shown();
    for (const auto* rules : {R"j({"rules":{"cpu":{"limit":0}}})j", R"j({"rules":{"cpu":{"limit":101}}})j",
                              R"j({"rules":{"disk":{"seconds":9999}}})j", R"j({"rules":{"discreet":[""]}})j",
                              R"j({"rules":{"discreet":["1","2","3","4","5","6","7","8","9"]}})j", "rules"}) {
        check(alerts.set(rules).has_value(), std::string("refused: ") + rules);
    }
    check(alerts.shown() == before, "and nothing changed");
    alerts.look(cpu(100), 0, 1);
    check(!alerts.waiting(), "nothing's on by itself");
    check(!alerts.set(R"j({"rules":{"cpu":{"enabled":true,"limit":50,"seconds":0,"tell":["mail"]},"temperature":{"enabled":true}}})j"),
          "rules are taken");
    for (std::uint64_t turn = 0; turn < 400; ++turn) {
        alerts.look(cpu((turn / 2) % 2 == 0 ? 90 : 0), turn * 10'000, static_cast<std::int64_t>(turn));
    }
    int waited = 0;
    for (; alerts.waiting() && waited < 1000; ++waited) {
        alerts.told();
    }
    check(waited == 20, "what waits for the relay doesn't pile up");
}

}  // namespace

int main() {
    it_takes_a_while();
    a_discreet_way();
    a_restart();
    nonsense();
    return failures == 0 ? 0 : 1;
}
