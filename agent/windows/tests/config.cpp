// What this machine goes by, from its file and its fleets (service/config.hpp),
// as agent/linux/src/config.rs's own tests have it.

#include "service/config.hpp"
#include "service/config_sync.hpp"

#include <cstdio>
#include <string>
#include <string_view>

using namespace hawk::service;

namespace {

int failures = 0;

void check(bool ok, const std::string& what) {
    std::printf("%s %s\n", ok ? "ok    " : "FAILED", what.c_str());
    failures += ok ? 0 : 1;
}

constexpr std::string_view kAuto = "[[remote]]\nloosen = \"auto\"\n";

Fleet::Inner fleet(std::string name, std::string_view settings) {
    return {.name = std::move(name), .parent = std::nullopt, .settings = parse_fleet_settings(settings).value()};
}

MachineConfig parse(std::string_view text) {
    return parse_machine_config(text).value();
}

const SettingValue kMachine = std::string("machine");

// Why not; empty if it was made.
std::string refusal(std::string_view text, const ConfigChanges& changes, bool may_loosen,
                    const MachineConfig& running = {}) {
    const Editor by{.may_loosen = may_loosen, .running = running};
    const auto   edited = edit_config_text(text, changes, &by);
    return edited.has_value() ? std::string{} : edited.error();
}

void from_afar() {
    const std::string loose(kAuto);
    for (const std::string_view key : {"shell.enabled", "shell.system", "files.enabled"}) {
        const ConfigChanges change{{std::string(key), true}};
        const std::string   name(key);
        check(refusal("", change, true).contains("at the machine"), name + " is the machine's to turn on");
        check(refusal(loose, change, false).contains("may not"), name + " takes a permission");
        check(refusal(loose, change, true).empty(), name + " can be turned on if it says so");
    }
    const std::string   on = "[[shell]]\nenabled = true\n";
    const ConfigChanges off{{"shell.enabled", false}, {"scripts.enabled", false}, {"displays.shareable", std::string("primary")}};
    check(refusal(on, off, false).empty(), "off is for anyone who may change it");
    check(refusal(on, {{"shell.enabled", true}, {"stream.quality", std::string("low")}}, false).empty(),
          "what's on already can be sent along");
    check(refusal("", {{"shell.command", std::string("cmd.exe")}}, true).contains("locked"), "what a shell is stays here");
    check(refusal("[[locked]]\nkeys = []\n", {{"shell.command", std::string("cmd.exe")}}, true).empty(),
          "unless nothing is locked");

    const ConfigChanges close{{"remote.loosen", kMachine}};
    const ConfigChanges open{{"remote.loosen", std::string("auto")}};
    const auto          closed = edit_config_text(loose, close, nullptr).value_or("");
    check(refusal(loose, close, false).empty() && refusal(closed, open, true).contains("at the machine"),
          "that itself goes one way");
    check(!refusal("", {{"remote.loosen", std::string("auto")}, {"shell.enabled", true}}, true).empty(),
          "nor together with it");
    check(refusal("", {{"update.policy", std::string("auto")}}, true).contains("at the machine") &&
              refusal("", {{"update.policy", std::string("off")}}, false).empty(),
          "new versions go one way too");
}

void from_the_fleet() {
    const std::string loose(kAuto);
    const std::string on = "[[shell]]\nenabled = true\n";
    const auto paris = fleet("Paris", "+shell.enabled=true,+files.enabled=true,stream.quality=low,shell.keep_minutes=5");
    auto       config = within(parse(loose), {{paris}});
    check(config.shell.enabled && config.files.enabled && !config.shell.system, "it turns things on");
    check(config.stream.quality == QualityPreset::low && config.shell.keep_minutes == 5, "and says how");
    config = within(parse(""), {{paris}});
    check(!config.shell.enabled && !config.files.enabled && config.stream.quality == QualityPreset::low,
          "not where the machine keeps that to itself");
    check(within(parse(on), {{paris}}).shell.enabled, "its own stands then");

    const auto company = fleet("Company", "shell.enabled=false,files.enabled=false,metrics.enabled=false");
    config = within(parse(loose), {{paris, company}});
    check(config.shell.enabled && config.files.enabled && !config.metrics.enabled, "the nearest one's counts");
    check(config.fleets.at("shell.enabled") == "Paris" && config.fleets.at("metrics.enabled") == "Company", "by name");
    const auto said = by_fleets(within(parse(loose), {{paris, company}}));
    check(said.contains(R"("shell.enabled":{"value":"true","by":"Paris","looser":true})") &&
              said.contains(R"("metrics.enabled":{"value":"false","by":"Company","looser":false})") &&
              said.contains(R"("shell.keep_minutes":{"value":"5","by":"Paris","looser":false})"),
          "hawk-setup can say so: " + said);
    check(by_fleets(within(parse(""), {{fleet("Paris", "+shell.enabled=true")}})) == "{}", "but not what doesn't count");
    check(!within(parse(on), {{company}}).shell.enabled, "off always counts");

    for (const std::string_view said : {"shell.enabled=true", "shell.enabled=yes", "+shell.enabled=yes"}) {
        check(!within(parse(loose + on), {{fleet("Paris", said)}}).shell.enabled, std::string(said) + " is off");
    }
    check(within(parse(loose), {{fleet("Paris", "displays.shareable=some")}}).displays.shareable == ShareableDisplays::primary,
          "a word nobody knows shares the least");
    config = within(parse(loose), {{fleet("Paris", "stream.quality=best,made_later.x=1,shell.keep_minutes=9999999,relay.url=x")}});
    check(config.stream.quality == QualityPreset::automatic && config.fleets.empty(), "what makes no sense is passed over");
    check(within(parse(loose + on + "[[locked]]\nkeys = [\"shell.enabled\"]\n"), {{company}}).shell.enabled,
          "what's locked is the machine's");
    auto mistaken = parse(loose + on);
    mistaken.mistaken = true;
    check(!within(mistaken, {{company}}).shell.enabled && !within(mistaken, {{paris}}).files.enabled,
          "a mistake in the file only lets it close");

    check(refusal(loose, {{"stream.quality", std::string("high")}}, true, within(parse(loose), {{paris}})).contains("Paris"),
          "it's changed where it's said");
    const ConfigSnapshot snapshot{.version = "v", .text = loose, .config = parse(loose)};
    const auto           shown = config_reply(&snapshot, {{paris}}, true, false, false, "");
    check(shown.contains(R"("fleet":"Paris")") && shown.contains(R"("refused":[true])") && shown.contains(R"("refused":[])"),
          "and shown so");
}

void for_good() {
    auto       file = parse(kAuto);
    const auto said = [&](std::string_view settings) { return onwards(file, {{fleet("Paris", settings), fleet("Company", "stream.quality=low")}}); };
    check(said("+remote.loosen=auto").empty() && said("remote.loosen=x").empty(), "nothing to close");
    const auto changes = said("remote.loosen=machine,update.policy=off");
    check(changes == ConfigChanges{{"remote.loosen", kMachine}, {"update.policy", std::string("off")}}, "it closes both");
    const auto text = edit_config_text(kAuto, changes, nullptr).value_or("");
    check(parse(text).remote.loosen == Takes::here && parse(text).update.policy == UpdatePolicy::off, "in its file");
    hold(file, changes);
    check(file.remote.loosen == Takes::here && said("+remote.loosen=auto,+update.policy=auto").empty(), "and it stays so");
}

void what_is_new() {
    const auto usual = terms(parse(""));
    check(usual.access == Takes::now && usual.looser == Takes::here && usual.wait == 24 * 3600, "new access counts at once");
    const std::string text = "[[remote]]\nloosen = \"wait\"\naccess = \"accept\"\nwait_hours = 2\n";
    const auto        waits = terms(parse(text));
    check(waits.access == Takes::here && waits.looser == Takes::later && waits.wait == 7200, "or as the file says");
    for (const std::string_view wrong : {"access = \"never\"", "loosen = \"no\"", "wait_hours = 0", "wait_hours = 721"}) {
        check(!parse_machine_config("[[remote]]\n" + std::string(wrong) + "\n").has_value(), std::string(wrong) + " is a mistake");
    }

    const Above fresh{.fleets = {fleet("Paris", "+shell.enabled=true,scripts.enabled=false")}, .fresh = {"shell.enabled"}};
    auto        config = within(parse(text), fresh);
    check(!config.shell.enabled && !config.scripts.enabled && !config.fleets.contains("shell.enabled"), "its fleet's looser ones wait");
    check(within(parse(text), {fresh.fleets}).shell.enabled && within(parse(kAuto), fresh).shell.enabled, "until they needn't");

    check(refusal(text, {{"shell.enabled", true}}, true).contains("fleet"), "only its fleet can turn them on then");
    const auto hours = [](std::uint64_t hours) { return ConfigChanges{{"remote.wait_hours", hours}}; };
    check(refusal(text, hours(1), true).contains("at the machine") && refusal(text, hours(3), false).empty(), "it only gets longer");
    check(!refusal(text, {{"remote.access", std::string("wait")}}, true).empty(), "and stricter");
    const auto said = [&](std::string_view settings) { return onwards(parse(text), {{fleet("Paris", settings)}}); };
    check(said("remote.wait_hours=1,remote.access=auto,remote.loosen=auto").empty(), "from its fleet too");
    const auto changes = said("remote.wait_hours=72,remote.loosen=machine");
    const auto after = terms(parse(edit_config_text(text, changes, nullptr).value_or("")));
    check(changes.size() == 2 && after.wait == 72 * 3600 && after.looser == Takes::here, "which it keeps");
    const ConfigSnapshot snapshot{.version = "v", .text = text, .config = parse(text)};
    const auto           shown = config_reply(&snapshot, {}, true, true, false, "");
    check(shown.contains(R"("min":2,"max":720)") && shown.contains(R"("refused":["auto","wait"])"), "and is shown so");
}

}  // namespace

int main() {
    from_afar();
    from_the_fleet();
    for_good();
    what_is_new();
    std::printf("%d failed\n", failures);
    return failures == 0 ? 0 : 1;
}
