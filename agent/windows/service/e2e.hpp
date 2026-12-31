#pragma once

#include "access.hpp"
#include "common/input_pipe.hpp"
#include "config.hpp"
#include "crypto.hpp"
#include "machine_key.hpp"
#include "power.hpp"
#include "process_control.hpp"
#include "statement.hpp"

#include <chrono>
#include <cstddef>
#include <cstdint>
#include <functional>
#include <memory>
#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <vector>

// End-to-end encryption, the machine's side. The relay passes everything
// between this machine and its viewers' browsers but is trusted with none
// of it: the machine goes by the signed list of its fleet (access.hpp) for
// who may do what, and every viewer gets a key exchange signed by the
// machine's own key (see dashboard/src/security/e2e.ts for the browser's side
// and client/src/statement.rs for the statement format).
namespace hawk::service {

// --- Enrollment --------------------------------------------------------------

// What the relay is told about the enrollment code: base64 SHA-256 of its
// canonical form. The code itself never leaves the machine.
[[nodiscard]] std::string enroll_code_hash(std::string_view code);

// HMAC of `what` under a key derived from the code, with `context` saying what
// it is: this machine's public key ("hawk-enroll-machine-v1"), or the hash of
// its fleet's first change ("hawk-enroll-fleet-v1").
[[nodiscard]] crypto::Sha256Digest enroll_binding(std::string_view code, std::string_view context,
                                                  std::span<const std::byte> what);

// "AB12 CD34 ...": the first 16 bytes of SHA-256(public_key), as the
// dashboard shows it, for the owner to compare.
[[nodiscard]] std::string fingerprint(std::span<const std::byte> public_key);

// --- Viewers -------------------------------------------------------------------

// What a viewer asked of the machine's clipboard, once ViewerHub checked
// that they and the machine's config allow it.
struct ClipboardRequest {
    enum class Op : std::uint8_t { set, get };
    Op          op = Op::get;
    std::string text;  // set: valid UTF-8, within the configured max_size
};

// A process a viewer asked to end, once ViewerHub checked that they may end
// some; whose, `permissions` say (process_control.hpp).
struct EndProcessRequest {
    ProcessTarget target;
    Permissions   permissions;
};

// One message of the file or shell channel, either way, once opened: what
// it is, a JSON header saying which transfer or shell and where, and bytes
// (file data, terminal input or output). See files.hpp and shell.hpp for
// the ops.
struct ChannelMessage {
    std::uint8_t  op = 0;
    std::string   header;
    crypto::Bytes data;
};

// Every viewer of this machine on the current relay connection: what each one
// may do, their session keys, the stream keys the frames are sealed with, and
// what their input is holding down. What they ask is held to what they may do
// at that moment.
//
// Thread-safety: join(), take_changes() and leave() are for the relay thread,
// the rest for any; all of it is serialized inside.
// Messages for the relay go out through `send`, under the same lock, so a
// new stream key always reaches viewers before the first frame under it.
class ViewerHub {
public:
    using Sender = std::function<void(const std::string&)>;

    ViewerHub(const MachineKey& key, std::string machine_id, Access& access, const MachineConfig& config, Sender send);
    ~ViewerHub();
    ViewerHub(const ViewerHub&) = delete;
    ViewerHub& operator=(const ViewerHub&) = delete;
    ViewerHub(ViewerHub&&) = delete;
    ViewerHub& operator=(ViewerHub&&) = delete;

    // A viewer's signed join request: answers with a viewer_accept (and the
    // stream keys) or a viewer_reject, but not before all there is of the
    // fleet's list is here.
    void join(std::uint64_t viewer, SignedStatement request);

    // What the relay passed on of the fleet's list; with `more`, the rest
    // follows. Goes by it at once: whoever has nothing left is refused. `each`
    // is Access::take's.
    void take_changes(const std::vector<SignedStatement>& changes, bool more,
                      const Access::Each& each = {});

    // What this viewer may do now. Empty when they're gone or refused.
    [[nodiscard]] std::optional<Admission> who(std::uint64_t viewer);
    [[nodiscard]] bool                     may(std::uint64_t viewer, std::string_view permission);
    // This person gave the password of the account `name`: for as long as
    // they're here, that's theirs to use (Admission::signed_in).
    void signed_in(std::uint64_t viewer, const std::string& person, const std::string& name, std::shared_ptr<void> token);

    // Refuses viewers whose shares ran out, once a second at most. Everything
    // here that asks what they may do has it done first; for when nothing
    // does, call it often.
    void check_access();

    // The viewer stopped watching (or was refused): moves everyone else to
    // a new stream key, and returns what lets go of its input.
    [[nodiscard]] std::vector<ipc::InputPacket> leave(std::uint64_t viewer);

    // Opens one sealed input event; returns it, ready for hawk-capture, if
    // it's genuine, new, and from someone who may control the screen; or who
    // could, and lets go of what they still hold.
    [[nodiscard]] std::optional<ipc::InputPacket> input(std::uint64_t viewer, std::string_view sealed);

    // Opens one sealed clipboard request; returns it if it's genuine, new,
    // and allowed: pasting and reading are apart, and neither works with the
    // clipboard off. A get is remembered, and answered by the next
    // deliver_clipboard().
    [[nodiscard]] std::optional<ClipboardRequest> clipboard(std::uint64_t viewer, std::string_view sealed);

    // Text read off the machine's clipboard, sealed for each viewer it's
    // for: those waiting on a get, or with `pushed` (a copy on the machine,
    // sync mode only) everyone allowed to read it. Truncated to max_size.
    void deliver_clipboard(std::string_view text, bool pushed);

    // A picture read off the machine's clipboard: the viewers it's for
    // (those waiting on a get, or with `pushed` everyone allowed to read
    // it, sync mode only) whose dashboard said it takes pictures, for
    // ClipboardImages to send it to. One waiting that doesn't is answered
    // with no text, as before pictures. None with `clipboard.images` off.
    [[nodiscard]] std::vector<std::uint64_t> deliver_clipboard_image(bool pushed);

    // Opens one sealed image-channel request (clipboard_images.hpp): a
    // hello, taken here, or an ack or cancel, returned. For viewers that may
    // use the clipboard, while `clipboard.images` is on.
    [[nodiscard]] std::optional<ChannelMessage> clipboard_image(std::uint64_t viewer, std::string_view sealed);

    // Opens one sealed chunk of a picture to paste, sealed apart from the
    // requests. For a viewer that may not set the clipboard's pictures it's
    // still opened (to say which paste is refused), and `refusal` says why.
    [[nodiscard]] std::optional<ChannelMessage> clipboard_image_put(std::uint64_t viewer, std::string_view sealed,
                                                                    std::string& refusal);

    // Seals an image-channel message for one viewer and sends it. False
    // when that viewer is gone, may no longer read the clipboard's
    // pictures, or never said it takes them.
    bool send_clipboard_image(std::uint64_t viewer, const ChannelMessage& message);

    // Seals the image channel's small answers (progress, done, error,
    // skipped) on the viewer's reply key instead, with clipboard text: the
    // relay passes those with its events, which it never drops, where
    // chunks share a queue with file data that it may. False when that
    // viewer is gone or refused.
    bool send_clipboard_image_reply(std::uint64_t viewer, const ChannelMessage& message);

    // Opens one sealed file-channel message; returns it if it's genuine,
    // new, and from someone who may do something with files, while file
    // transfer is on. What it asks for is for whoever does it to check.
    [[nodiscard]] std::optional<ChannelMessage> file(std::uint64_t viewer, std::string_view sealed);

    // Seals a file-channel message for one viewer and sends it. False when
    // that viewer is gone, refused, or no longer allowed files.
    bool send_file(std::uint64_t viewer, const ChannelMessage& message);

    // The same for the shell channel: whoever may open terminals or run
    // scripts, while the config has the shell on.
    [[nodiscard]] std::optional<ChannelMessage> shell(std::uint64_t viewer, std::string_view sealed);
    bool send_shell(std::uint64_t viewer, const ChannelMessage& message);

    // The same for the metrics channel (metrics.hpp): whoever may
    // see something of this machine's health, while the config has metrics on.
    [[nodiscard]] std::optional<ChannelMessage> metrics(std::uint64_t viewer, std::string_view sealed);
    bool send_metrics(std::uint64_t viewer, const ChannelMessage& message);

    // Opens one sealed power request; returns the action if it's genuine,
    // new, and from someone who may do that one.
    [[nodiscard]] std::optional<PowerAction> power(std::uint64_t viewer, std::string_view sealed);

    // Opens a sealed request for the list of output devices: true if it's
    // genuine, new, and from someone who may hear the machine.
    [[nodiscard]] bool audio_devices(std::uint64_t viewer, std::string_view sealed);

    // Opens a sealed choice of output device; returns its endpoint id
    // (empty for the default) if it's genuine, new, and from someone who may
    // hear the machine. Not checked against the devices there are.
    [[nodiscard]] std::optional<std::string> audio_select(std::uint64_t viewer, std::string_view sealed);

    // Seals an audio-channel message (the device list) for one viewer and
    // sends it. False when that viewer is gone or refused.
    bool send_audio(std::uint64_t viewer, const ChannelMessage& message);

    // Opens a sealed request for the machine's config: true if it's
    // genuine, new, and from someone who may see it.
    [[nodiscard]] bool config_get(std::uint64_t viewer, std::string_view sealed);

    // Opens a sealed change to the config; returns its JSON (config_sync.hpp
    // checks what it says) if it's genuine, new, and from someone who may.
    [[nodiscard]] std::optional<std::string> config_set(std::uint64_t viewer, std::string_view sealed);

    // Seals a config-channel message (the config and its schema) for one
    // viewer and sends it. False when that viewer is gone or may not read it.
    bool send_config(std::uint64_t viewer, const ChannelMessage& message);

    // Opens a sealed quality preset; returns it if it's genuine, new, one
    // there is, and from someone who may control the screen.
    [[nodiscard]] std::optional<QualityPreset> quality(std::uint64_t viewer, std::string_view sealed);

    // Opens a sealed choice of display; returns its id if it's genuine, new,
    // could be one, and from someone who may control the screen.
    [[nodiscard]] std::optional<std::string> display(std::uint64_t viewer, std::string_view sealed);

    // Opens a sealed Ctrl+Alt+Del: true if it's genuine, new, and from
    // someone who may press it.
    [[nodiscard]] bool sas(std::uint64_t viewer, std::string_view sealed);

    // Tells that viewer whether it was pressed: an empty `error` for yes,
    // otherwise why not. Sealed on its reply key.
    void send_sas_result(std::uint64_t viewer, std::string_view error);

    // Opens a sealed process to end: returns it if it's genuine, new, names
    // a process, and is from someone who may end some. Anyone else is told.
    [[nodiscard]] std::optional<EndProcessRequest> end_process(std::uint64_t viewer, std::string_view sealed);

    // Tells that viewer whether it was ended, and why not. Sealed on its
    // reply key.
    void send_end_process_result(std::uint64_t viewer, const ProcessTarget& target, const EndProcessOutcome& outcome);

    // The clipboard rules from now on, after a change to the config.
    // Viewers already admitted were told the old ones, and are held to the
    // new ones.
    void set_clipboard(const ClipboardConfig& clipboard);

    // "AB12 CD34 ..." for the viewer's identity key, for the log; empty
    // for a viewer that isn't here.
    [[nodiscard]] std::string fingerprint_of(std::uint64_t viewer);

    // One encoded frame (or with `audio`, one Opus packet), sealed under
    // the current stream key, in the binary layout the relay forwards. Sound
    // has a key of its own, which only those who may hear it have.
    [[nodiscard]] crypto::Bytes seal_frame(std::span<const std::byte> access_unit, bool keyframe,
                                           std::chrono::microseconds timestamp, bool audio = false);

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
};

}  // namespace hawk::service
