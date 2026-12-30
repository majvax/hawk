#pragma once

#include "service/access.hpp"
#include "service/crypto.hpp"

#include <windows.h>
#include <bcrypt.h>

#include <array>
#include <cstdint>
#include <cstdio>
#include <filesystem>
#include <format>
#include <map>
#include <span>
#include <string>
#include <string_view>
#include <vector>

// Accounts that can sign, and the fleet of one that has a machine called `m1`
// in it, for the tests (as agent/linux/src/access.rs has).
namespace hawk::test {

class Account {
public:
    Account() {
        BCryptOpenAlgorithmProvider(&provider_, BCRYPT_ECDSA_P256_ALGORITHM, nullptr, 0);
        BCryptGenerateKeyPair(provider_, &key_, 256, 0);
        BCryptFinalizeKeyPair(key_, 0);
        std::array<unsigned char, sizeof(BCRYPT_ECCKEY_BLOB) + 64> blob{};
        ULONG                                                      size = 0;
        BCryptExportKey(key_, nullptr, BCRYPT_ECCPUBLIC_BLOB, blob.data(), static_cast<ULONG>(blob.size()), &size, 0);
        blob[sizeof(BCRYPT_ECCKEY_BLOB) - 1] = 4;
        name = crypto::base64_encode(std::as_bytes(std::span(blob).subspan(sizeof(BCRYPT_ECCKEY_BLOB) - 1)));
    }
    ~Account() {
        BCryptDestroyKey(key_);
        BCryptCloseAlgorithmProvider(provider_, 0);
    }
    Account(const Account&) = delete;
    Account& operator=(const Account&) = delete;
    Account(Account&&) = delete;
    Account& operator=(Account&&) = delete;

    [[nodiscard]] service::SignedStatement sign(std::string statement) const {
        auto                          hash = crypto::sha256(crypto::as_bytes(statement));
        std::array<unsigned char, 64> signature{};
        ULONG                         size = 0;
        BCryptSignHash(key_, nullptr, reinterpret_cast<PUCHAR>(hash.data()), static_cast<ULONG>(hash.size()),
                       signature.data(), static_cast<ULONG>(signature.size()), &size, 0);
        return {.statement = std::move(statement),
                .signature = crypto::base64_encode(std::as_bytes(std::span(signature)))};
    }

    // X || Y || d: the private key as well.
    [[nodiscard]] crypto::Bytes save() const {
        crypto::Bytes blob(sizeof(BCRYPT_ECCKEY_BLOB) + 96);
        ULONG         size = 0;
        BCryptExportKey(key_, nullptr, BCRYPT_ECCPRIVATE_BLOB, reinterpret_cast<PUCHAR>(blob.data()),
                        static_cast<ULONG>(blob.size()), &size, 0);
        blob.erase(blob.begin(), blob.begin() + sizeof(BCRYPT_ECCKEY_BLOB));
        return blob;
    }

    std::string name;  // the public key, base64

private:
    BCRYPT_ALG_HANDLE provider_ = nullptr;
    BCRYPT_KEY_HANDLE key_ = nullptr;
};

inline constexpr std::int64_t kHomeNow = 1'800'000'000;

struct Home {
    using Fields = std::map<std::string, std::string>;

    Account                               owner;
    Account                               machine;
    service::Access                       access;
    std::vector<service::SignedStatement> changes;

    // Kept in `folder`, if there's one.
    explicit Home(std::filesystem::path folder = {}) : access(std::move(folder), true) {
        changes.push_back(sign("create", {{"name", "Home"}, {"address", "o@example.com"}}));
        if (const auto enrolled = access.enroll("m1", machine.name, changes.front()); !enrolled.has_value()) {
            std::printf("FAILED a machine is enrolled: %s\n", enrolled.error().c_str());
        }
        change("add-machine", {{"id", "m1"}, {"key", machine.name}, {"into", "home"}});
        access.caught_up();
    }

    // The next change, by the owner unless said otherwise, without passing it
    // on.
    [[nodiscard]] service::SignedStatement sign(std::string_view kind, const Fields& fields,
                                                const Account* by = nullptr) const {
        const Account& author = by != nullptr ? *by : owner;
        const auto     previous =
            changes.empty() ? "-" : crypto::base64_encode(crypto::sha256(crypto::as_bytes(changes.back().statement)));
        auto statement = std::format("hawk-fleet-v1\nfleet=home\nnumber={}\nprevious={}\nby={}\ntime={}\nchange={}",
                                     changes.size() + 1, previous, author.name, kHomeNow - 1000, kind);
        for (const auto& [field, value] : fields) {
            statement += std::format("\n{}={}", field, value);
        }
        return author.sign(std::move(statement));
    }

    // Whether the machine took it.
    bool change(std::string_view kind, const Fields& fields) {
        changes.push_back(sign(kind, fields));
        const auto before = access.number();
        access.take({changes.back()}, {}, kHomeNow);
        return access.number() == before + 1;
    }

    // With some of the usual fields replaced. A person has one share here.
    bool share(const Account& with, const std::string& permissions, const Fields& others = {}) {
        Fields fields = others;
        fields.merge(Fields{{"id", share_of(with)},
                            {"machine", "m1"},
                            {"key", machine.name},
                            {"person", with.name},
                            {"address", "g@example.com"},
                            {"permissions", permissions},
                            {"from", "-"},
                            {"until", "-"},
                            {"once", "0"}});
        return change("share", fields);
    }
    bool unshare(const Account& with) { return change("remove-group", {{"id", share_of(with)}}); }

    [[nodiscard]] static std::string share_of(const Account& with) {
        std::string id = with.name.substr(20, 20);
        for (auto& letter : id) {
            letter = letter == '+' || letter == '/' || letter == '=' ? '-' : letter;
        }
        return id;
    }
};

}  // namespace hawk::test
