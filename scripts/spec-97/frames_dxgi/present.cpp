// Per-process DXGI call recorder. Start with --pid <running process> --out <new json path>.
// stdout is READY after the PID- and event-filtered provider is enabled. Stop on "stop", EOF or target
// exit.
#include "etw.hpp"
#include <algorithm>
#include <map>
#include <cstdlib>
#include <cwchar>
#include <sstream>
#include <filesystem>
#include <system_error>
struct Frame {
    long long start_qpc = 0, end_qpc = 0;
    DWORD tid = 0;
    unsigned chain = 0, flags = 0, sync_interval = 0, hresult = 0;
};
template <class T> T field(const Trace::Event &e, size_t i) {
    T v;
    memcpy(&v, e.data.data() + i, sizeof(v));
    return v;
}
struct ScopeHandle {
    HANDLE h = nullptr;
    ~ScopeHandle() {
        if (h && h != INVALID_HANDLE_VALUE)
            CloseHandle(h);
    }
};
bool same_app(HANDLE process) {
    wchar_t path[32768];
    DWORD n = _countof(path);
    if (!QueryFullProcessImageNameW(process, 0, path, &n))
        return false;
    auto basename = std::filesystem::path(path).filename().wstring();
    return !_wcsicmp(basename.c_str(), L"llmusage-native.exe") ||
           !_wcsicmp(basename.c_str(), L"synth.exe");
}
// The input reader owns no trace resources. If the target exits, the main thread
// can close the ETW session without waiting for the controlling pipe to close.
static DWORD WINAPI wait_command(void *) {
    const HANDLE input = GetStdHandle(STD_INPUT_HANDLE);
    DWORD n;
    char c, command[5]{};
    unsigned pos = 0;
    while (ReadFile(input, &c, 1, &n, nullptr) && n) {
        if (c == '\r')
            continue;
        if (c == '\n') {
            if (pos == 4 && !_strnicmp(command, "stop", 4))
                break;
            pos = 0;
        } else if (pos < sizeof(command))
            command[pos++] = c;
    }
    return 0;
}
int run(DWORD pid, const wchar_t *filename) {
    // The controller supplies exactly one process that it launched in an isolated home.
    ScopeHandle target{OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, FALSE, pid)};
    if (!target.h || !same_app(target.h) || WaitForSingleObject(target.h, 0) != WAIT_TIMEOUT) {
        fprintf(stderr, "Expected one live synthetic or llmusage-native process.\n");
        return 2;
    }
    ScopeHandle out{
        CreateFileW(filename, GENERIC_WRITE, 0, nullptr, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, nullptr)};
    if (out.h == INVALID_HANDLE_VALUE) {
        fprintf(stderr, "Cannot create new output file (error %lu).\n", GetLastError());
        return 2;
    }
    LARGE_INTEGER hz;
    QueryPerformanceFrequency(&hz);
    Trace t;
    t.pid = pid;
    t.start();
    ScopeHandle command{CreateThread(nullptr, 0, wait_command, nullptr, 0, nullptr)};
    if (!command.h)
        throw std::runtime_error("Cannot monitor command pipe");
    const HANDLE waits[]{target.h, command.h};
    const auto start = stamp();
    puts("READY");
    fflush(stdout);
    DWORD status = WaitForMultipleObjects(_countof(waits), waits, FALSE, INFINITE);
    const auto end = stamp();
    const bool ended = status != WAIT_OBJECT_0 + 1 || WaitForSingleObject(target.h, 0) != WAIT_TIMEOUT;
    if (ended)
        CancelSynchronousIo(command.h);
    t.finish();
    auto &p = t.block.p;
    std::stable_sort(t.events.begin(), t.events.end(), [](auto &x, auto &y) { return x.qpc < y.qpc; });
    std::vector<Frame> frames;
    std::map<DWORD, size_t> pending;
    std::map<std::uint64_t, unsigned> chains;
    size_t unmatched = 0, unsupported = 0;
    for (auto &e : t.events) {
        if (e.version != 0 || e.len != (e.id == 42 ? 24 : 4)) {
            ++unsupported;
            continue;
        }
        if (e.id == 42) {
            if (pending.count(e.tid))
                ++unmatched;
            auto addr = field<std::uint64_t>(e, 0);
            auto [it, added] = chains.try_emplace(addr, static_cast<unsigned>(chains.size() + 1));
            pending[e.tid] = frames.size();
            frames.push_back(
                Frame{e.qpc, 0, e.tid, it->second, field<unsigned>(e, 8), field<unsigned>(e, 12), 0});
        } else if (auto it = pending.find(e.tid); it != pending.end()) {
            auto &f = frames[it->second];
            f.end_qpc = e.qpc;
            f.hresult = field<unsigned>(e, 0);
            pending.erase(it);
        } else
            ++unmatched;
    }
    unmatched += pending.size();
    const bool intact = !ended && !unsupported && !unmatched && !t.rejected && !t.stop_result &&
                        !t.read_result && !t.close_result && !p.EventsLost && !p.RealTimeBuffersLost &&
                        !p.LogBuffersLost;
    std::ostringstream json;
    json << "{\n \"source\":\"etw_dxgi\",\"pid\":" << pid << ",\"qpc_hz\":" << hz.QuadPart
         << ",\"start_qpc\":" << start << ",\"end_qpc\":" << end
         << ",\n \"trace_intact\":" << (intact ? "true" : "false")
         << ",\"target_ended\":" << (ended ? "true" : "false") << ",\"events_lost\":" << p.EventsLost
         << ",\"buffers_lost\":" << p.RealTimeBuffersLost + p.LogBuffersLost
         << ",\"unmatched\":" << unmatched << ",\"unsupported\":" << unsupported
         << ",\"rejected\":" << t.rejected << ",\"stop_result\":" << t.stop_result
         << ",\"read_result\":" << t.read_result << ",\"close_result\":" << t.close_result
         << ",\"chain_count\":" << chains.size() << ",\n \"frames\":[";
    bool first = true;
    for (auto &f : frames) {
        json << (first ? "" : ",") << "\n  {\"start_qpc\":" << f.start_qpc
             << ",\"end_qpc\":" << f.end_qpc << ",\"tid\":" << f.tid << ",\"chain\":" << f.chain
             << ",\"flags\":" << f.flags << ",\"sync_interval\":" << f.sync_interval
             << ",\"hresult\":" << f.hresult << "}";
        first = false;
    }
    json << "\n ]\n}\n";
    const std::string data = json.str();
    DWORD written = 0;
    if (!WriteFile(out.h, data.data(), static_cast<DWORD>(data.size()), &written, nullptr) ||
        written != data.size()) {
        fprintf(stderr, "Failed to write report.\n");
        return 3;
    }
    return intact ? 0 : 4;
}
int wmain(int argc, wchar_t **argv) try {
    if (argc != 5 || wcscmp(argv[1], L"--pid") || wcscmp(argv[3], L"--out")) {
        fprintf(stderr, "Usage: present.exe --pid <PID> --out <new-file.json>\n");
        return 2;
    }
    wchar_t *end = nullptr;
    auto pid = wcstoull(argv[2], &end, 10);
    if (!pid || *end || pid > MAXDWORD)
        return 2;
    return run(static_cast<DWORD>(pid), argv[4]);
} catch (std::exception &e) {
    fprintf(stderr, "%s\n", e.what());
    return 1;
}
