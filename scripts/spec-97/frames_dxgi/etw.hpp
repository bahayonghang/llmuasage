#pragma once
#include <algorithm>
#include <windows.h>
#include <evntrace.h>
#include <evntcons.h>
#include <cstdio>
#include <cstdint>
#include <vector>
#include <thread>
#include <array>
#include <stdexcept>
#include <string>
#include <cstring>
static const GUID provider = {
    0xca11c036, 0x0102, 0x4a2d, {0xa6, 0xad, 0xf0, 0x3c, 0xfe, 0xd5, 0xd3, 0xc9}};
static long long stamp() {
    LARGE_INTEGER i;
    QueryPerformanceCounter(&i);
    return i.QuadPart;
}
struct Trace {
    DWORD pid = GetCurrentProcessId();
    struct TraceBlock {
        EVENT_TRACE_PROPERTIES p;
        wchar_t namebuf[1024];
    } block{};
    wchar_t name[100]{};
    EVENT_TRACE_LOGFILEW lf{};
    TRACEHANDLE writer = 0, reader = INVALID_PROCESSTRACE_HANDLE;
    bool active = false;
    std::thread thread;
    ULONG read_result = 99999, stop_result = 99999, close_result = 99999;
    struct Event {
        long long qpc;
        DWORD tid;
        WORD id;
        BYTE version;
        WORD len;
        std::array<unsigned char, 24> data;
    };
    std::vector<Event> events;
    size_t rejected = 0;
    static void WINAPI callback(EVENT_RECORD *rec) {
        auto self = reinterpret_cast<Trace *>(rec->UserContext);
        const auto &h = rec->EventHeader;
        if (!IsEqualGUID(h.ProviderId, provider))
            return;
        if (h.ProcessId != self->pid) {
            ++self->rejected;
            return;
        }
        if (h.EventDescriptor.Id != 42 && h.EventDescriptor.Id != 43) {
            ++self->rejected;
            return;
        }
        Event out{h.TimeStamp.QuadPart,      h.ThreadId,          h.EventDescriptor.Id,
                  h.EventDescriptor.Version, rec->UserDataLength, {}};
        if (rec->UserData)
            memcpy(out.data.data(), rec->UserData, (std::min)(sizeof out.data, (size_t)out.len));
        if (self->events.size() >= 500000) {
            ++self->rejected;
            return;
        }
        try {
            self->events.push_back(out);
        } catch (...) {
            ++self->rejected;
        }
    }
    static void check(ULONG rc, const char *method) {
        if (rc)
            throw std::runtime_error(std::string(method) + "=" + std::to_string(rc));
    }
    void start() {
        events.reserve(2048);
        swprintf_s(name, L"LLMUsageSyntheticProbe_%u", GetCurrentProcessId());
        auto &p = block.p;
        p.Wnode.BufferSize = sizeof(block);
        p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        p.Wnode.ClientContext = 1;
        p.BufferSize = 32;
        p.MinimumBuffers = 4;
        p.MaximumBuffers = 32;
        p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING;
        p.FlushTimer = 1;
        p.LoggerNameOffset = offsetof(TraceBlock, namebuf);
        check(StartTraceW(&writer, name, &p), "StartTraceW");
        active = true;
        lf.LoggerName = name;
        lf.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD |
                              PROCESS_TRACE_MODE_RAW_TIMESTAMP;
        lf.EventRecordCallback = callback;
        lf.Context = this;
        reader = OpenTraceW(&lf);
        if (reader == INVALID_PROCESSTRACE_HANDLE)
            throw std::runtime_error("OpenTraceW=" + std::to_string(GetLastError()));
        thread = std::thread([this]() { read_result = ProcessTrace(&reader, 1, nullptr, nullptr); });
        EVENT_FILTER_DESCRIPTOR filters[2]{};
        filters[0].Type = EVENT_FILTER_TYPE_PID;
        filters[0].Ptr = (ULONGLONG)&pid;
        filters[0].Size = sizeof pid;
        struct Ids {
            BOOLEAN enabled;
            UCHAR reserved;
            USHORT n;
            USHORT ids[2];
        } ids{1, 0, 2, {42, 43}};
        filters[1].Type = EVENT_FILTER_TYPE_EVENT_ID;
        filters[1].Ptr = (ULONGLONG)&ids;
        filters[1].Size = sizeof ids;
        ENABLE_TRACE_PARAMETERS ep{};
        ep.Version = ENABLE_TRACE_PARAMETERS_VERSION_2;
        ep.FilterDescCount = 2;
        ep.EnableFilterDesc = filters;
        check(EnableTraceEx2(writer, &provider, EVENT_CONTROL_CODE_ENABLE_PROVIDER, TRACE_LEVEL_VERBOSE,
                             2, 0, 1000, &ep),
              "EnableTraceEx2");
    }
    void finish() {
        if (!active)
            return;
        active = false;
        stop_result = ControlTraceW(writer, name, &block.p, EVENT_TRACE_CONTROL_STOP);
        if (thread.joinable() && !stop_result)
            thread.join();
        if (reader != INVALID_PROCESSTRACE_HANDLE)
            close_result = CloseTrace(reader);
        if (thread.joinable())
            thread.join();
    }
    ~Trace() { finish(); }
};
