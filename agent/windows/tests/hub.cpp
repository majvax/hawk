// Viewers coming to a machine and what they get to do there
// (service/e2e.hpp): each plays a dashboard's side, keys and all.

#include "home.hpp"

#include "service/access.hpp"
#include "service/config.hpp"
#include "service/crypto.hpp"
#include "service/e2e.hpp"
#include "service/machine_key.hpp"

#include <windows.h>

#include <glaze/glaze.hpp>

#include <algorithm>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <format>
#include <map>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace {

namespace crypto = hawk::crypto;
namespace svc = hawk::service;
using hawk::test::Account;
using hawk::test::Home;

int failures = 0;

void check(bool ok, const std::string& what) {
    std::printf("%s %s\n", ok ? "ok    " : "FAILED", what.c_str());
    failures += ok ? 0 : 1;
}

// What the machine told the relay, of any kind.
struct Said {
    std::string                type;
    std::uint64_t              viewer = 0;
    std::string                statement;
    std::string                wrapped_key;
    std::string                clipboard;
    bool                       files = false;
    bool                       shell = false;
    bool                       analytics = false;
    std::string                reason;
    std::string                sealed;
};

std::string field(std::string_view statement, std::string_view name) {
    const auto wanted = std::format("\n{}=", name);
    const auto from = statement.find(wanted);
    if (from == std::string_view::npos) {
        return {};
    }
    const auto rest = statement.substr(from + wanted.size());
    return std::string(rest.substr(0, rest.find('\n')));
}

crypto::Bytes counted(std::uint64_t counter) {
    crypto::Bytes bytes;
    for (int shift = 56; shift >= 0; shift -= 8) {
        bytes.push_back(static_cast<std::byte>((counter >> shift) & 0xFFU));
    }
    return bytes;
}

// Someone's dashboard.
class Viewer {
public:
    Viewer(const Account& who, std::uint64_t number) : who_(who), number_(number) {}

    svc::SignedStatement join(std::int64_t fleet_number) {
        exchange_ = crypto::ExchangeKey::generate();
        counter_ = 0;
        asked_ = who_.sign(std::format("hawk-join-v1\nmachine=m1\nviewer={}\nephemeral={}\nfleet_number={}\ntime=1", who_.name,
                                       crypto::base64_encode(exchange_->public_key()), fleet_number));
        return asked_;
    }

    void hear(const Said& said) {
        if (said.type == "viewer_reject") {
            rejected = said.reason;
        } else if (said.type == "viewer_accept") {
            accepted = said;
            const auto ephemeral = crypto::base64_decode(field(said.statement, "ephemeral")).value();
            keys_ = crypto::hkdf_sha256(exchange_->agree(ephemeral).value(),
                                        crypto::sha256(crypto::as_bytes(asked_.statement)), "hawk-session-v1", 288);
            stream_.clear();
            keep(said.wrapped_key);
        } else if (said.type == "stream_key") {
            keep(said.wrapped_key);
        } else {
            told.push_back(said);
        }
    }

    // As input, a power request, and so on.
    std::string seal(std::string_view kind, std::string_view text) {
        const auto counter = counted(++counter_);
        auto       nonce = counter;
        nonce.resize(crypto::gcm_iv_size);
        auto       out = counter;
        const auto sealed = key(0).encrypt(nonce, std::as_bytes(std::span(text)), crypto::as_bytes(kind));
        out.insert(out.end(), sealed.begin(), sealed.end());
        return crypto::base64_encode(out);
    }

    // Whether this frame opens for them.
    bool opens(const crypto::Bytes& frame) {
        const auto                all = std::span<const std::byte>(frame);
        std::uint32_t             id = 0;
        for (int i = 10; i < 14; ++i) {
            id = (id << 8U) | std::to_integer<std::uint32_t>(frame.at(static_cast<std::size_t>(i)));
        }
        const auto found = stream_.find(id);
        return found != stream_.end() &&
               crypto::AesGcm::create(found->second)->decrypt(all.subspan(14, 12), all.subspan(26), all.first(14)).has_value();
    }

    std::optional<Said> accepted;
    std::string         rejected;
    std::vector<Said>   told;

private:
    [[nodiscard]] crypto::AesGcm key(std::size_t nth) const {
        return crypto::AesGcm::create(std::span(keys_).subspan(nth * 32, 32)).value();
    }

    void keep(const std::string& wrapped) {
        if (wrapped.empty()) {
            return;
        }
        const auto bytes = crypto::base64_decode(wrapped).value();
        const auto all = std::span<const std::byte>(bytes);
        const auto plain = key(1).decrypt(all.first(12), all.subspan(12), crypto::as_bytes("hawk-stream-key-v1")).value();
        std::uint32_t id = 0;
        for (std::size_t i = 0; i < 4; ++i) {
            id = (id << 8U) | std::to_integer<std::uint32_t>(plain[i]);
        }
        stream_.insert_or_assign(id, crypto::Bytes(plain.begin() + 4, plain.end()));
    }

    const Account&                          who_;
    std::uint64_t                           number_;
    std::optional<crypto::ExchangeKey>      exchange_;
    svc::SignedStatement                    asked_;
    crypto::Bytes                           keys_;
    std::uint64_t                           counter_ = 0;
    std::map<std::uint32_t, crypto::Bytes>  stream_;
};

// A machine on a relay that passes everything on.
struct Desk {
    Home                              home;
    svc::MachineKey                   key;
    std::map<std::uint64_t, Viewer*>  viewers;
    std::optional<svc::ViewerHub>     hub;

    explicit Desk(svc::MachineKey machine_key) : key(std::move(machine_key)) {
        svc::MachineConfig config;
        config.files.enabled = true;
        config.shell.enabled = true;
        config.clipboard.mode = svc::ClipboardMode::sync;
        hub.emplace(key, "m1", home.access, config, [this](const std::string& text) {
            Said said;
            if (glz::read<glz::opts{.error_on_unknown_keys = false}>(said, text)) {
                check(false, "it can be read: " + text);
            } else if (const auto viewer = viewers.find(said.viewer); viewer != viewers.end()) {
                viewer->second->hear(said);
            }
        });
    }

    void join(Viewer& viewer, std::uint64_t number, std::int64_t fleet_number = 0) {
        viewers[number] = &viewer;
        hub->join(number, viewer.join(fleet_number));
    }

    // One of the owner's changes, as the relay passes it on.
    void change(std::string_view kind, const Home::Fields& fields) {
        home.changes.push_back(home.sign(kind, fields));
        hub->take_changes({home.changes.back()}, false);
    }

    crypto::Bytes frame(bool sound) {
        return hub->seal_frame(std::as_bytes(std::span(std::string_view("a picture"))), true, std::chrono::microseconds(5), sound);
    }
};

constexpr std::string_view kClick = R"({"kind":"key","code":"KeyA","down":true})";
constexpr std::string_view kLetGo = R"({"kind":"key","code":"KeyA","down":false})";

void who_gets_what(Desk& desk) {
    Account guest;
    Account stranger;
    desk.home.share(guest, "screen.watch,screen.control,clipboard.paste,power.lock");
    Viewer owner(desk.home.owner, 1);
    Viewer shared(guest, 2);
    Viewer nobody(stranger, 3);
    desk.join(owner, 1);
    check(!owner.accepted.has_value() && owner.rejected.empty(), "nobody gets an answer before the fleet's list is here");
    desk.hub->take_changes({}, true);
    check(!owner.accepted.has_value(), "all of it");
    desk.hub->take_changes({}, false);
    check(owner.accepted.has_value() && field(owner.accepted->statement, "permissions") == "*,*@*" && owner.accepted->files &&
              owner.accepted->shell && owner.accepted->analytics && owner.accepted->clipboard == "sync",
          "then the owner is let in, to everything: " + owner.rejected);
    desk.join(shared, 2);
    check(shared.accepted.has_value() &&
              field(shared.accepted->statement, "permissions") == "clipboard.paste,power.lock,screen.control,screen.watch" &&
              !shared.accepted->files && !shared.accepted->shell && !shared.accepted->analytics &&
              shared.accepted->clipboard == "sync",
          "and a guest to what they have: " + shared.rejected);
    desk.join(nobody, 3);
    check(!nobody.accepted.has_value() && nobody.rejected.contains("don't have access"), "but not a stranger");

    check(owner.opens(desk.frame(false)) && shared.opens(desk.frame(false)), "both see the picture");
    check(owner.opens(desk.frame(true)) && !shared.opens(desk.frame(true)), "only who may hear it can open the sound");

    check(desk.hub->input(2, shared.seal("hawk-input-v1", kClick)).has_value(), "who may control presses a key");
    check(desk.hub->power(2, shared.seal("hawk-power-v1", "\x01")) == svc::PowerAction::lock &&
              !desk.hub->power(2, shared.seal("hawk-power-v1", "\x03")).has_value(),
          "may lock it, but not restart it");
    check(desk.hub->clipboard(2, shared.seal("hawk-clipboard-v1", "\x01hi")).has_value() &&
              !desk.hub->clipboard(2, shared.seal("hawk-clipboard-v1", "\x02")).has_value(),
          "may paste, but not read");
    desk.hub->deliver_clipboard("copied", true);
    check(owner.told.size() == 1 && shared.told.empty(), "nor is told what's copied there");
    check(!desk.hub->config_get(2, shared.seal("hawk-config-get-v1", "")) && !desk.hub->sas(2, shared.seal("hawk-sas-v1", "")) &&
              desk.hub->config_get(1, owner.seal("hawk-config-get-v1", "")) && desk.hub->sas(1, owner.seal("hawk-sas-v1", "")),
          "and what they have no tick for is ignored");
    check(!desk.hub->end_process(2, shared.seal("hawk-end-process-v1", R"({"pid":7,"started":1})")).has_value() &&
              shared.told.size() == 1 && shared.told.back().type == "end_process",
          "one who may not end a process is told");
    const auto ends = desk.hub->end_process(1, owner.seal("hawk-end-process-v1", R"({"pid":7,"started":1})"));
    check(ends.has_value() && ends->permissions.has("health.end@system"), "the owner ends it as the service");
    const auto sealed = shared.seal("hawk-input-v1", kClick);
    check(desk.hub->input(2, sealed).has_value() && !desk.hub->input(2, sealed).has_value(), "nothing counts twice");

    // The owner changes the share, with a key still held down.
    const auto change = [&](const std::string& permissions) {
        desk.change("share", {{"id", Home::share_of(guest)}, {"machine", "m1"}, {"key", desk.home.machine.name},
                              {"person", guest.name}, {"address", "g@example.com"}, {"permissions", permissions},
                              {"from", "-"}, {"until", "-"}, {"once", "0"}});
    };
    change("screen.watch,files.see@user");
    check(!desk.hub->input(2, shared.seal("hawk-input-v1", R"({"kind":"key","code":"KeyB","down":true})")).has_value() &&
              desk.hub->input(2, shared.seal("hawk-input-v1", kLetGo)).has_value() &&
              !desk.hub->input(2, shared.seal("hawk-input-v1", kLetGo)).has_value(),
          "who may no longer control lets go of what they held, and that's all");
    check(shared.opens(desk.frame(false)) && desk.hub->may(2, "files.see@user"), "what they still have, or got, works");
    change("files.see@user");
    check(!shared.opens(desk.frame(false)) && owner.opens(desk.frame(false)) && owner.opens(desk.frame(true)),
          "who may no longer watch can't open what follows, and the rest can");
    check(desk.hub->who(2).has_value(), "though they're still here");
    desk.change("remove-group", {{"id", Home::share_of(guest)}});
    check(shared.rejected.contains("don't have access") && !desk.hub->who(2).has_value(), "until nothing is left");

    const auto newest = static_cast<std::int64_t>(desk.home.changes.size());
    desk.join(owner, 1, newest + 1);
    check(owner.rejected.contains("newest changes") && !desk.hub->who(1).has_value(), "nobody is while a change is held back");
    desk.change("rename-fleet", {{"id", "home"}, {"name", "Ours"}});
    desk.join(owner, 1, newest + 1);
    check(desk.hub->who(1).has_value(), "and once it's here, they are");
    static_cast<void>(desk.hub->leave(1));
    static_cast<void>(desk.hub->leave(2));
}

void one_visit(Desk& desk) {
    Account guest;
    desk.home.share(guest, "screen.watch", {{"once", "1"}});
    Viewer once(guest, 7);
    desk.join(once, 7);
    check(once.accepted.has_value() && desk.hub->who(7)->once, "someone comes for one visit");
    static_cast<void>(desk.hub->leave(7));
    check(!desk.home.access.who(guest.name, svc::unix_seconds() + 61).has_value(), "which is over once they leave");
}

}  // namespace

int main() {
    auto key = svc::MachineKey::create(L"HawkHubTest");
    if (!key.has_value()) {
        std::printf("FAILED a key for this machine: %s\n", key.error().c_str());
        return 1;
    }
    {
        Desk desk(std::move(*key));
        who_gets_what(desk);
        one_visit(desk);
    }
    static_cast<void>(svc::MachineKey::destroy(L"HawkHubTest"));
    std::printf("%d failed\n", failures);
    return failures == 0 ? 0 : 1;
}
