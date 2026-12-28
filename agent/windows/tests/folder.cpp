// Unpacks good and bad folders (service/folder.hpp) in a temporary one.

#include "service/file_names.hpp"
#include "service/folder.hpp"

#include <algorithm>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <string>
#include <string_view>
#include <thread>
#include <vector>

namespace {

namespace fs = std::filesystem;
using hawk::service::FolderUnpack;
using hawk::service::win::UniqueHandle;

int failures = 0;

void check(bool ok, const std::string& what) {
    std::printf("%s %s\n", ok ? "ok    " : "FAILED", what.c_str());
    failures += ok ? 0 : 1;
}

UniqueHandle self() {
    HANDLE token = nullptr;
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_IMPERSONATE, &token);
    return UniqueHandle(token);
}

struct Bench {
    fs::path root = fs::temp_directory_path() / ("hawk-folder-" + std::to_string(GetCurrentProcessId()));
    fs::path dir = root / "Hawk";
    fs::path packed = dir / ".hawk-0123.part";

    Bench() { fs::create_directories(dir); }
    ~Bench() { hawk::service::remove_folder(LR"(\\?\)" + root.wstring()); }

    void pack(std::string_view index, std::string_view contents, std::int64_t claimed = -1) {
        const auto    length = claimed < 0 ? index.size() : static_cast<std::uint64_t>(claimed);
        std::ofstream out(packed, std::ios::binary);
        for (int shift = 0; shift < 64; shift += 8) {
            out.put(static_cast<char>((length >> shift) & 0xFF));
        }
        out << index << contents;
    }

    // Its name, or "!" and why it has none.
    std::string unpack(const std::wstring& name = L"Photos") {
        FolderUnpack unpack(self(), dir.wstring(), packed.wstring(), name);
        for (int i = 0; i < 6000; ++i) {
            if (const auto result = unpack.result()) {
                return result->has_value() ? hawk::service::win::to_utf8(**result) : "!" + result->error();
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        return "!never over";
    }

    // Everything under the drop folder, and nothing beside it.
    std::vector<std::string> all() const {
        std::vector<std::string> found;
        for (const auto& entry : fs::recursive_directory_iterator(root)) {
            const auto path = entry.path().lexically_relative(root).generic_u8string();
            if (path != u8"Hawk") {
                found.emplace_back(path.begin(), path.end());
            }
        }
        std::ranges::sort(found);
        return found;
    }

    std::string text(const std::string& path) const {
        std::ifstream in(dir / fs::path(std::u8string(path.begin(), path.end())), std::ios::binary);
        return {std::istreambuf_iterator<char>(in), {}};
    }
};

using All = std::vector<std::string>;

void whole_folders() {
    Bench bench;
    bench.pack(R"([{"path":"a.txt","size":5},{"path":"sub/été/b.txt","size":3},{"path":"empty/inside"},{"path":"nothing","size":0}])",
               "hellotwo");
    check(bench.unpack() == "Photos", "a folder gets its name");
    check(bench.all() == All{"Hawk/Photos", "Hawk/Photos/a.txt", "Hawk/Photos/empty", "Hawk/Photos/empty/inside",
                             "Hawk/Photos/nothing", "Hawk/Photos/sub", "Hawk/Photos/sub/été",
                             "Hawk/Photos/sub/été/b.txt"},
          "all of it is there, and what was packed is gone");
    check(bench.text("Photos/a.txt") == "hello" && bench.text("Photos/sub/été/b.txt") == "two", "with its contents");
    check((GetFileAttributesW((bench.dir / "Photos").c_str()) & FILE_ATTRIBUTE_HIDDEN) == 0, "to be seen");

    bench.pack("[]", "");
    check(bench.unpack() == "Photos (1)", "a second one gets another name");
    bench.pack("[]", "");
    check(bench.unpack(L"v1.2") == "v1.2", "dots in a folder's name");
    bench.pack("[]", "");
    check(bench.unpack(L"v1.2") == "v1.2 (1)", "aren't an extension");
}

void names_windows_cannot_have() {
    Bench bench;
    bench.pack(R"([{"path":"a:b","size":1},{"path":"a?b","size":1},{"path":"README","size":1},{"path":"readme","size":1},)"
               R"({"path":"nul.txt","size":1},{"path":"dots../x.","size":1},{"path":"Sub/1","size":1},{"path":"sub/2","size":1}])",
               "12345678");
    check(bench.unpack() == "Photos", "names Windows can't have");
    check(bench.all() == All{"Hawk/Photos", "Hawk/Photos/README", "Hawk/Photos/Sub", "Hawk/Photos/Sub/1",
                             "Hawk/Photos/Sub/2", "Hawk/Photos/_nul.txt", "Hawk/Photos/a_b", "Hawk/Photos/a_b (1)",
                             "Hawk/Photos/dots", "Hawk/Photos/dots/x", "Hawk/Photos/readme (1)"},
          "are replaced, and none overwrites another");
}

void deep_ones() {
    Bench       bench;
    std::string path;
    for (int i = 0; i < 40; ++i) {
        path += "a folder with a long name/";
    }
    bench.pack(R"([{"path":")" + path + R"(end.txt","size":2}])", "ok");
    check(bench.unpack() == "Photos", "paths over 260 characters");
}

void bad_ones() {
    const auto refused = [](const std::string& what, std::string_view index, std::string_view contents,
                            std::int64_t claimed = -1) {
        Bench bench;
        bench.pack(index, contents, claimed);
        const auto answer = bench.unpack();
        check(answer.starts_with('!') && bench.all().empty(), "refused, leaving nothing: " + what);
    };
    refused("out of the folder", R"([{"path":"../out.txt","size":1}])", "x");
    refused("out of it from inside", R"([{"path":"a/../../out.txt","size":1}])", "x");
    refused("from the root", R"([{"path":"/out.txt","size":1}])", "x");
    refused("no name", R"([{"path":"","size":1}])", "x");
    refused("a folder without a name", R"([{"path":"a//b","size":1}])", "x");
    refused("more than there is", R"([{"path":"a","size":9}])", "x");
    refused("less than there is", R"([{"path":"a","size":1}])", "xy");
    refused("sizes that wrap around", R"([{"path":"a","size":18446744073709551615},{"path":"b","size":2}])", "x");
    refused("no index", "", "", 1000);
    refused("an index that never ends", "[]", "", 0x7FFFFFFFFFFFFFFF);
    refused("something else", "hello", "");

    // These can't leave the folder either, being names in it.
    Bench bench;
    bench.pack(R"([{"path":"..\\..\\out.txt","size":1},{"path":"C:\\out.txt","size":1},{"path":"a.txt:stream","size":1}])", "123");
    check(bench.unpack() == "Photos" &&
              bench.all() == All{"Hawk/Photos", "Hawk/Photos/a.txt_stream", "Hawk/Photos/out (1).txt", "Hawk/Photos/out.txt"},
          "backslashes, drives and streams stay inside");
}

void given_up() {
    Bench       bench;
    std::string index = "[";
    for (int i = 0; i < 5000; ++i) {
        index += (i == 0 ? "" : ",") + std::string(R"({"path":")") + std::to_string(i % 50) + "/" + std::to_string(i) +
                 R"(","size":1})";
    }
    bench.pack(index + "]", std::string(5000, 'x'));
    {
        const FolderUnpack unpack(self(), bench.dir.wstring(), bench.packed.wstring(), L"Photos");
        std::this_thread::sleep_for(std::chrono::milliseconds(50));
    }
    check(bench.all() == All{"Hawk/.hawk-0123.part"}, "given up halfway, only what was packed is left");
    const auto start = std::chrono::steady_clock::now();
    check(bench.unpack() == "Photos", "5,000 files");
    const std::chrono::duration<double> took = std::chrono::steady_clock::now() - start;
    std::printf("       in %.1f s\n", took.count());
}

}  // namespace

int main() {
    whole_folders();
    names_windows_cannot_have();
    deep_ones();
    bad_ones();
    given_up();
    return failures == 0 ? 0 : 1;
}
