// Installs programs, as far as the registry goes, for this user only, and
// looks for them in the inventory (service/inventory.hpp).

#include "service/inventory.hpp"

#include <windows.h>

#include <cstdio>
#include <string>

namespace {

int failures = 0;

void check(bool ok, const std::string& what) {
    std::printf("%s %s\n", ok ? "ok    " : "FAILED", what.c_str());
    failures += ok ? 0 : 1;
}

bool has(const std::string& text, const std::string& part) {
    return text.find(part) != std::string::npos;
}

const std::wstring kUninstall = LR"(SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\)";

void put(const std::wstring& key, const wchar_t* name, const std::wstring& value) {
    RegSetKeyValueW(HKEY_CURRENT_USER, (kUninstall + key).c_str(), name, REG_SZ, value.c_str(),
                    static_cast<DWORD>((value.size() + 1) * sizeof(wchar_t)));
}

void put(const std::wstring& key, const wchar_t* name, DWORD value) {
    RegSetKeyValueW(HKEY_CURRENT_USER, (kUninstall + key).c_str(), name, REG_DWORD, &value, sizeof(value));
}

}  // namespace

int main() {
    const hawk::service::InventoryBasics basics{
        .hostname = "studio", .os = "Windows", .cpu = "Processor", .cores = 4, .threads = 8, .memory = 1024, .graphics = {"Card"}};

    put(L"HawkTestOne", L"DisplayName", L"  Hawk \"test\" \u00e9\x0007diteur ");
    put(L"HawkTestOne", L"DisplayVersion", L"1.2.3");
    put(L"HawkTestOne", L"Publisher", L"Example");
    put(L"HawkTestOne", L"InstallDate", L"20261227");
    put(L"HawkTestOne", L"EstimatedSize", 10);
    put(L"HawkTestSame", L"DisplayName", L"hawk \"test\" \u00e9diteur");
    put(L"HawkTestSame", L"DisplayVersion", L"1.2.3");
    put(L"HawkTestPart", L"DisplayName", L"Hawk hidden part");
    put(L"HawkTestPart", L"SystemComponent", 1);
    put(L"HawkTestUpdate", L"DisplayName", L"Hawk hidden update");
    put(L"HawkTestUpdate", L"ParentKeyName", L"HawkTestOne");
    put(L"HawkTestOdd", L"DisplayName", L"Hawk odd " + std::wstring(500, L'x'));
    put(L"HawkTestOdd", L"InstallDate", L"20261399");

    const auto json = inventory_json(basics, true, true);
    const auto fewer = inventory_json(basics, true, true, json.size() - 1);
    for (const auto* key : {L"One", L"Same", L"Part", L"Update", L"Odd"}) {
        RegDeleteTreeW(HKEY_CURRENT_USER, (kUninstall + L"HawkTest" + key).c_str());
    }

    const std::string name = "awk \\\"test\\\" \xc3\xa9" "diteur\",\"version\":\"1.2.3\"";
    check(has(json, name), "a program that was installed");
    check(json.find(name) == json.rfind(name), "only once");
    check(has(json, "\"size\":10240,\"installed\":1798329600"), "its size and day");
    check(!has(json, "hidden"), "not its parts and updates");
    check(has(json, "Hawk odd xxx") && !has(json, std::string(100, 'x')), "a long name is cut");
    check(has(json, "\"hostname\":\"studio\"") && has(json, "\"cores\":4,\"threads\":8"), "the computer itself");
    check(has(json, "\"more\":0"), "all of them fit");
    check(fewer.size() < json.size() && !has(fewer, "\"more\":0"), "those that don't are counted");
    std::printf("%zu bytes\n", json.size());
    return failures == 0 ? 0 : 1;
}
