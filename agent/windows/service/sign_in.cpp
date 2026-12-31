#include "sign_in.hpp"

#include "accounts.hpp"
#include "may.hpp"

#include <glaze/glaze.hpp>
#include <spdlog/spdlog.h>

#include <algorithm>
#include <array>
#include <chrono>
#include <condition_variable>
#include <cstddef>
#include <deque>
#include <expected>
#include <mutex>
#include <optional>
#include <string>
#include <thread>
#include <utility>

namespace hawk::service {

namespace {

using Clock = std::chrono::steady_clock;

// Wrong ones, by one person and by everyone, in `kWindow`. Windows often locks an
// account itself after ten, which would shut out whoever's it is.
constexpr std::size_t kMaxWrong = 5;
constexpr std::size_t kMaxWrongTogether = 10;
constexpr auto        kWindow = std::chrono::minutes(15);
// Before saying no, whatever for: how long it took would say which accounts
// there are.
constexpr auto        kNoSooner = std::chrono::seconds(3);
constexpr std::size_t kMaxWaiting = 16;
constexpr std::size_t kMaxPassword = 511;

constexpr std::string_view kWrong =
    "that name or password is wrong, or the computer doesn't let it be used this way";
constexpr std::string_view kTooMany =
    "too many wrong passwords on this machine; try again in a quarter of an hour";

struct Header {
    std::string                id;
    std::optional<std::string> account;
};

struct Answer {
    std::string                id;
    std::string                account;
    std::optional<std::string> problem;
};

struct Request {
    std::uint64_t    viewer = 0;
    SignIns::Channel channel = SignIns::Channel::shell;
    ChannelMessage   message;
};

struct Try {
    std::string       person;
    Clock::time_point when;
};

// A wrong one, to be told so later.
struct Refusal {
    std::uint64_t     viewer = 0;
    SignIns::Channel  channel = SignIns::Channel::shell;
    Answer            answer;
    Clock::time_point when;
};

}  // namespace

struct SignIns::Impl {
    std::mutex              mutex;
    std::condition_variable wake;
    std::deque<Request>     queue;
    bool                    stopping = false;

    // Held while it's used. Taken after nothing, and before the hub's own.
    std::mutex          hub_mutex;
    ViewerHub*          hub = nullptr;
    std::deque<Refusal> refusals;  // the soonest first

    // Worker thread only.
    std::deque<Try> tries;

    std::jthread worker;

    Impl() : worker([this] { run(); }) {}
    ~Impl() {
        {
            const std::lock_guard lock(mutex);
            stopping = true;
        }
        wake.notify_all();
        worker.join();
    }
    Impl(const Impl&) = delete;
    Impl& operator=(const Impl&) = delete;
    Impl(Impl&&) = delete;
    Impl& operator=(Impl&&) = delete;

    void run() {
        for (;;) {
            std::optional<Request> request;
            {
                std::unique_lock lock(mutex);
                wake.wait_for(lock, std::chrono::milliseconds(200), [this] { return stopping || !queue.empty(); });
                if (stopping) {
                    break;
                }
                if (!queue.empty()) {
                    request = std::move(queue.front());
                    queue.pop_front();
                }
            }
            if (request.has_value()) {
                serve(*request);
                SecureZeroMemory(request->message.data.data(), request->message.data.size());
            }
            refuse();
        }
    }

    // With hub_mutex held.
    void answer(std::uint64_t viewer, Channel channel, const Answer& answer) const {
        const ChannelMessage message{
            .op = sign_in_op::signed_in, .header = glz::write_json(answer).value_or("{}"), .data = {}};
        if (channel == Channel::file) {
            hub->send_file(viewer, message);
        } else {
            hub->send_shell(viewer, message);
        }
    }

    void refuse() {
        const std::lock_guard lock(hub_mutex);
        while (!refusals.empty() && refusals.front().when <= Clock::now()) {
            const auto refusal = std::move(refusals.front());
            refusals.pop_front();
            if (hub != nullptr) {
                answer(refusal.viewer, refusal.channel, refusal.answer);
            }
        }
    }

    [[nodiscard]] bool may_try(const std::string& person) {
        while (!tries.empty() && Clock::now() - tries.front().when > kWindow) {
            tries.pop_front();
        }
        if (tries.size() >= kMaxWrongTogether ||
            static_cast<std::size_t>(std::ranges::count(tries, person, &Try::person)) >= kMaxWrong) {
            return false;
        }
        tries.push_back({.person = person, .when = Clock::now()});
        return true;
    }

    void serve(const Request& request) {
        const auto no_sooner = Clock::now() + kNoSooner;
        Header     header;
        if (glz::read<glz::opts{.error_on_unknown_keys = false}>(header, request.message.header)) {
            return;
        }
        const auto who = [&]() -> std::optional<Admission> {
            const std::lock_guard lock(hub_mutex);
            return hub != nullptr ? hub->who(request.viewer) : std::nullopt;
        }();
        if (!who.has_value()) {
            return;
        }
        Answer     said{.id = header.id, .account = header.account.value_or("user"), .problem = {}};
        const auto as = As::parse(header.account);
        constexpr std::array things{may::terminal, may::scripts, may::files_see, may::files_get, may::files_send};
        bool                 wrong = false;
        std::expected<win::SignedIn, std::string> token = std::unexpected(std::string(kWrong));
        if (std::ranges::none_of(things, [&](auto thing) { return who->may(std::format("{}@password", thing)); })) {
            said.problem = "you may not use an account of this machine with its password";
        } else if (!as.has_value() || as->kind != As::Kind::named) {
            said.problem = "only an account by its name has a password to sign in with";
        } else if (!may_try(who->key)) {
            said.problem = kTooMany;
        } else {
            const auto  data = std::as_bytes(std::span(request.message.data));
            std::string password(reinterpret_cast<const char*>(data.data()), data.size());
            if (!password.empty() && password.size() <= kMaxPassword && !password.contains('\0')) {
                token = win::sign_in_with(as->name, password);
            }
            SecureZeroMemory(password.data(), password.size());
            wrong = !token.has_value();
            if (wrong) {
                // Which it is, only this PC's own log says.
                spdlog::info("sign-in: {} wasn't signed in: {}", as->text(), token.error());
                said.problem = kWrong;
            } else {
                // The last one was right. Those before still count: whoever knows
                // one password could guess at another's for ever.
                tries.pop_back();
                said.account = As::named(token->name).text();
            }
        }
        const std::lock_guard lock(hub_mutex);
        if (hub == nullptr) {
            return;
        }
        if (token.has_value()) {
            hub->signed_in(request.viewer, who->key, token->name, token->token);
            spdlog::info("sign-in: viewer {} ({}) is {}'s account", request.viewer, hub->fingerprint_of(request.viewer),
                         token->name);
        }
        if (wrong) {
            refusals.push_back({.viewer = request.viewer,
                                .channel = request.channel,
                                .answer = std::move(said),
                                .when = no_sooner});
        } else {
            answer(request.viewer, request.channel, said);
        }
    }

    void set_hub(ViewerHub* next) {
        const std::lock_guard lock(hub_mutex);
        hub = next;
        refusals.clear();  // another connection numbers its viewers anew
    }
};

SignIns::SignIns() : impl_(std::make_unique<Impl>()) {}

SignIns::~SignIns() = default;

void SignIns::connect(ViewerHub& hub) {
    impl_->set_hub(&hub);
}

void SignIns::disconnect() {
    impl_->set_hub(nullptr);
    const std::lock_guard lock(impl_->mutex);
    impl_->queue.clear();
}

void SignIns::handle(std::uint64_t viewer, Channel channel, ChannelMessage message) {
    {
        const std::lock_guard lock(impl_->mutex);
        if (impl_->queue.size() >= kMaxWaiting) {
            return;
        }
        impl_->queue.push_back({.viewer = viewer, .channel = channel, .message = std::move(message)});
    }
    impl_->wake.notify_one();
}

}  // namespace hawk::service
