// lah-brain: the brain scan and brain dial tool of Local AI Harness 2.
//
// It runs a GGUF model with libllama and reads the model's internal layer
// outputs (the residual stream after each layer, tensors "l_out-N") through
// libllama's eval callback.
//
// Commands (request as JSON on stdin, result as JSON on stdout, progress lines
// on stderr):
//   lah-brain scan    ScanRequest      -> BrainScan   (crates/harness-core/src/xray.rs)
//   lah-brain steer   DialBuildRequest -> DialBuild
//   lah-brain --version
//
// On failure stdout holds {"error": "<plain words>"} and the exit code is 1
// (bad request), 2 (the model or the run failed) or 3 (took too long).
// stderr lines: "progress: <plain words>", "check: <self-check>", "llama: <library error>".
//
// scan:
//   activity[L][t] = |l_out(L)[t] - l_out(L-1)[t]| / |l_out(L-1)[t]| (layer 0
//   against the input embedding), clipped to 0..1, for the last 64 tokens.
//   logit lens: for each layer, the final RMS norm (output_norm.weight, epsilon
//   from the GGUF) and the output matrix (output.weight, or token_embd.weight
//   when tied), read from the GGUF file and multiplied with ggml's CPU type
//   traits; softmax over the whole vocabulary; top_k words.
// steer:
//   per text, the mean of l_out-N over its tokens; per layer, mean over the
//   positive texts minus mean over the negative texts; written as a llama.cpp
//   control vector GGUF ("direction.N" for layers 1..n_layer-1, metadata
//   controlvector.model_hint and controlvector.layer_count, as read by
//   common/common.cpp common_control_vector_load_one).
//
// Built by scripts/build-brain.sh (macOS, Linux: libllama shared libraries) or
// scripts/build-brain.ps1 (Windows, MSVC or clang-cl: llama.dll import
// libraries) against the llama.cpp b11476 libraries the app bundles; headers
// for that build are in include/. Portable C++17: the few places that touch
// the operating system (file mapping, file names, binary stdin and stdout) sit
// under #ifdef _WIN32, and every file name is UTF-8 in and out.

#ifdef _WIN32
#ifndef NOMINMAX
#define NOMINMAX
#endif
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef _CRT_SECURE_NO_WARNINGS
#define _CRT_SECURE_NO_WARNINGS
#endif
// The llama.cpp release builds are DLLs: functions are imported from them.
#ifndef GGML_SHARED
#define GGML_SHARED
#endif
#ifndef LLAMA_SHARED
#define LLAMA_SHARED
#endif
#endif

#include "ggml-backend.h"
#include "ggml-cpu.h"
#include "ggml.h"
#include "gguf.h"
#include "llama.h"

#include <algorithm>
#include <atomic>
#include <cerrno>
#include <chrono>
#include <cmath>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <map>
#include <memory>
#include <mutex>
#include <set>
#include <stdexcept>
#include <string>
#include <thread>
#include <utility>
#include <vector>

#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#include <windows.h>
#else
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>
#endif

static const char * LAH_BRAIN_VERSION = "lah-brain 1 (llama.cpp b11476)";

// Limits (keep in step with crates/harness-core/src/xray.rs).
static const int MAX_TOKENS          = 2048;  // longest scanned text
static const int ACTIVITY_TOKENS     = 64;    // activity map covers the last 64 tokens
static const int MAX_LENS_POSITIONS  = 4;
static const int MAX_TOP_K           = 50;
static const int MAX_DIAL_EXAMPLES   = 64;    // per side
static const int MAX_DIAL_TEXT_TOKENS = 256;  // longer examples are cut
static const int DIAL_LAST_LAYER_ROWS = 64;   // rows of the last layer per example (see capture)
static const int DEFAULT_TIMEOUT_SECS = 295;  // the Rust side kills at 300

// ---------------------------------------------------------------------------
// Errors and output

struct BadRequest : std::runtime_error {
    explicit BadRequest(const std::string & m) : std::runtime_error(m) {}
};
struct RunFailed : std::runtime_error {
    explicit RunFailed(const std::string & m) : std::runtime_error(m) {}
};

// ---------------------------------------------------------------------------
// Operating system helpers (file names are UTF-8 everywhere).

#ifdef _WIN32
static std::wstring widen(const std::string & s) {
    if (s.empty()) {
        return std::wstring();
    }
    int n = MultiByteToWideChar(CP_UTF8, 0, s.data(), (int) s.size(), nullptr, 0);
    if (n <= 0) {
        return std::wstring();
    }
    std::wstring w((size_t) n, L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s.data(), (int) s.size(), &w[0], n);
    return w;
}

static std::string os_error_text() {
    return "Windows error " + std::to_string((unsigned long) GetLastError());
}
#else
static std::string os_error_text() {
    return strerror(errno);
}
#endif

static bool is_regular_file(const std::string & path) {
#ifdef _WIN32
    DWORD attr = GetFileAttributesW(widen(path).c_str());
    return attr != INVALID_FILE_ATTRIBUTES && (attr & FILE_ATTRIBUTE_DIRECTORY) == 0;
#else
    struct stat st;
    return stat(path.c_str(), &st) == 0 && S_ISREG(st.st_mode);
#endif
}

static void remove_file(const std::string & path) {
#ifdef _WIN32
    DeleteFileW(widen(path).c_str());
#else
    unlink(path.c_str());
#endif
}

// Moves `from` over `to` (replacing it). False, with `err` set, on failure.
static bool replace_file(const std::string & from, const std::string & to, std::string & err) {
#ifdef _WIN32
    if (!MoveFileExW(widen(from).c_str(), widen(to).c_str(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)) {
        err = os_error_text();
        return false;
    }
    return true;
#else
    if (rename(from.c_str(), to.c_str()) != 0) {
        err = os_error_text();
        return false;
    }
    return true;
#endif
}

// A whole file mapped read-only into memory.
struct MappedFile {
    const uint8_t * data = nullptr;
    size_t size = 0;
#ifdef _WIN32
    HANDLE file = INVALID_HANDLE_VALUE;
    HANDLE mapping = nullptr;
#else
    int fd = -1;
#endif

    MappedFile() = default;
    MappedFile(const MappedFile &) = delete;
    MappedFile & operator=(const MappedFile &) = delete;
    ~MappedFile() {
        close_all();
    }

    void close_all() {
#ifdef _WIN32
        if (data != nullptr) {
            UnmapViewOfFile(data);
        }
        if (mapping != nullptr) {
            CloseHandle(mapping);
        }
        if (file != INVALID_HANDLE_VALUE) {
            CloseHandle(file);
        }
        file = INVALID_HANDLE_VALUE;
        mapping = nullptr;
#else
        if (data != nullptr) {
            munmap(const_cast<uint8_t *>(data), size);
        }
        if (fd >= 0) {
            ::close(fd);
        }
        fd = -1;
#endif
        data = nullptr;
        size = 0;
    }

    void open(const std::string & path) {
#ifdef _WIN32
        file = CreateFileW(widen(path).c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr,
                           OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
        if (file == INVALID_HANDLE_VALUE) {
            throw RunFailed("could not open the model file: " + os_error_text());
        }
        LARGE_INTEGER len;
        if (!GetFileSizeEx(file, &len) || len.QuadPart <= 0) {
            throw RunFailed("could not read the model file's size");
        }
        mapping = CreateFileMappingW(file, nullptr, PAGE_READONLY, 0, 0, nullptr);
        if (mapping == nullptr) {
            throw RunFailed("could not map the model file into memory: " + os_error_text());
        }
        void * view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
        if (view == nullptr) {
            throw RunFailed("could not map the model file into memory: " + os_error_text());
        }
        data = (const uint8_t *) view;
        size = (size_t) len.QuadPart;
#else
        fd = ::open(path.c_str(), O_RDONLY);
        if (fd < 0) {
            throw RunFailed("could not open the model file: " + os_error_text());
        }
        struct stat st;
        if (fstat(fd, &st) != 0) {
            throw RunFailed("could not read the model file's size");
        }
        void * m = mmap(nullptr, (size_t) st.st_size, PROT_READ, MAP_SHARED, fd, 0);
        if (m == MAP_FAILED) {
            throw RunFailed("could not map the model file into memory: " + os_error_text());
        }
        data = (const uint8_t *) m;
        size = (size_t) st.st_size;
#endif
    }
};

static std::mutex g_out_mutex;
static bool g_out_done = false;

static void progress(const char * fmt, ...) {
    char buf[1024];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(buf, sizeof buf, fmt, ap);
    va_end(ap);
    fprintf(stderr, "progress: %s\n", buf);
    fflush(stderr);
}

static void check_line(const char * fmt, ...) {
    char buf[1024];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(buf, sizeof buf, fmt, ap);
    va_end(ap);
    fprintf(stderr, "check: %s\n", buf);
    fflush(stderr);
}

// libllama logs: only errors reach stderr (LAH_BRAIN_VERBOSE=1 shows all).
static bool g_verbose = false;
static ggml_log_level g_last_level = GGML_LOG_LEVEL_NONE;
static void log_cb(ggml_log_level level, const char * text, void *) {
    if (level != GGML_LOG_LEVEL_CONT) {
        g_last_level = level;
    }
    if (g_verbose) {
        fputs(text, stderr);
        return;
    }
    if (g_last_level == GGML_LOG_LEVEL_ERROR) {
        if (level != GGML_LOG_LEVEL_CONT) {
            fputs("llama: ", stderr);
        }
        fputs(text, stderr);
    }
}

// ---------------------------------------------------------------------------
// Minimal JSON

namespace json {

struct Value {
    enum class Kind { Null, Bool, Number, String, Array, Object };
    Kind kind = Kind::Null;
    bool b = false;
    double num = 0;
    std::string str;
    std::vector<Value> arr;
    std::vector<std::pair<std::string, Value>> obj;

    const Value * find(const char * key) const {
        if (kind != Kind::Object) {
            return nullptr;
        }
        for (const auto & kv : obj) {
            if (kv.first == key) {
                return &kv.second;
            }
        }
        return nullptr;
    }
    bool is_null() const { return kind == Kind::Null; }
};

class Parser {
  public:
    explicit Parser(const std::string & s) : s_(s) {}

    Value parse() {
        Value v = value(0);
        ws();
        if (i_ != s_.size()) {
            fail("extra text after the request");
        }
        return v;
    }

  private:
    const std::string & s_;
    size_t i_ = 0;

    [[noreturn]] void fail(const char * what) {
        throw BadRequest(std::string("the request is not valid JSON: ") + what + " (at byte " + std::to_string(i_) + ")");
    }
    void ws() {
        while (i_ < s_.size() && (s_[i_] == ' ' || s_[i_] == '\t' || s_[i_] == '\n' || s_[i_] == '\r')) {
            i_++;
        }
    }
    bool lit(const char * w) {
        size_t n = strlen(w);
        if (s_.compare(i_, n, w) == 0) {
            i_ += n;
            return true;
        }
        return false;
    }
    Value value(int depth) {
        if (depth > 64) {
            fail("nested too deeply");
        }
        ws();
        if (i_ >= s_.size()) {
            fail("unexpected end");
        }
        Value v;
        char c = s_[i_];
        if (c == '{') {
            i_++;
            v.kind = Value::Kind::Object;
            ws();
            if (i_ < s_.size() && s_[i_] == '}') {
                i_++;
                return v;
            }
            for (;;) {
                ws();
                if (i_ >= s_.size() || s_[i_] != '"') {
                    fail("expected a key");
                }
                std::string k = string();
                ws();
                if (i_ >= s_.size() || s_[i_] != ':') {
                    fail("expected ':'");
                }
                i_++;
                v.obj.emplace_back(std::move(k), value(depth + 1));
                ws();
                if (i_ < s_.size() && s_[i_] == ',') {
                    i_++;
                    continue;
                }
                if (i_ < s_.size() && s_[i_] == '}') {
                    i_++;
                    return v;
                }
                fail("expected ',' or '}'");
            }
        }
        if (c == '[') {
            i_++;
            v.kind = Value::Kind::Array;
            ws();
            if (i_ < s_.size() && s_[i_] == ']') {
                i_++;
                return v;
            }
            for (;;) {
                v.arr.push_back(value(depth + 1));
                ws();
                if (i_ < s_.size() && s_[i_] == ',') {
                    i_++;
                    continue;
                }
                if (i_ < s_.size() && s_[i_] == ']') {
                    i_++;
                    return v;
                }
                fail("expected ',' or ']'");
            }
        }
        if (c == '"') {
            v.kind = Value::Kind::String;
            v.str = string();
            return v;
        }
        if (lit("true")) {
            v.kind = Value::Kind::Bool;
            v.b = true;
            return v;
        }
        if (lit("false")) {
            v.kind = Value::Kind::Bool;
            return v;
        }
        if (lit("null")) {
            return v;
        }
        if (c == '-' || (c >= '0' && c <= '9')) {
            size_t start = i_;
            while (i_ < s_.size() && strchr("+-0123456789.eE", s_[i_]) != nullptr) {
                i_++;
            }
            std::string t = s_.substr(start, i_ - start);
            char * end = nullptr;
            errno = 0;
            v.num = strtod(t.c_str(), &end);
            if (end == nullptr || *end != '\0' || errno != 0 || !std::isfinite(v.num)) {
                fail("bad number");
            }
            v.kind = Value::Kind::Number;
            return v;
        }
        fail("unexpected character");
    }
    static void put_utf8(std::string & out, uint32_t cp) {
        if (cp < 0x80) {
            out += (char) cp;
        } else if (cp < 0x800) {
            out += (char) (0xC0 | (cp >> 6));
            out += (char) (0x80 | (cp & 0x3F));
        } else if (cp < 0x10000) {
            out += (char) (0xE0 | (cp >> 12));
            out += (char) (0x80 | ((cp >> 6) & 0x3F));
            out += (char) (0x80 | (cp & 0x3F));
        } else {
            out += (char) (0xF0 | (cp >> 18));
            out += (char) (0x80 | ((cp >> 12) & 0x3F));
            out += (char) (0x80 | ((cp >> 6) & 0x3F));
            out += (char) (0x80 | (cp & 0x3F));
        }
    }
    uint32_t hex4() {
        if (i_ + 4 > s_.size()) {
            fail("short \\u escape");
        }
        uint32_t v = 0;
        for (int k = 0; k < 4; k++) {
            char h = s_[i_++];
            v <<= 4;
            if (h >= '0' && h <= '9') {
                v |= (uint32_t) (h - '0');
            } else if (h >= 'a' && h <= 'f') {
                v |= (uint32_t) (h - 'a' + 10);
            } else if (h >= 'A' && h <= 'F') {
                v |= (uint32_t) (h - 'A' + 10);
            } else {
                fail("bad \\u escape");
            }
        }
        return v;
    }
    std::string string() {
        i_++;  // opening quote
        std::string out;
        for (;;) {
            if (i_ >= s_.size()) {
                fail("unterminated string");
            }
            char c = s_[i_++];
            if (c == '"') {
                return out;
            }
            if ((unsigned char) c < 0x20) {
                fail("control character in a string");
            }
            if (c != '\\') {
                out += c;
                continue;
            }
            if (i_ >= s_.size()) {
                fail("unterminated escape");
            }
            char e = s_[i_++];
            switch (e) {
                case '"': out += '"'; break;
                case '\\': out += '\\'; break;
                case '/': out += '/'; break;
                case 'b': out += '\b'; break;
                case 'f': out += '\f'; break;
                case 'n': out += '\n'; break;
                case 'r': out += '\r'; break;
                case 't': out += '\t'; break;
                case 'u': {
                    uint32_t cp = hex4();
                    if (cp >= 0xD800 && cp <= 0xDBFF) {
                        if (i_ + 2 <= s_.size() && s_[i_] == '\\' && s_[i_ + 1] == 'u') {
                            i_ += 2;
                            uint32_t lo = hex4();
                            if (lo >= 0xDC00 && lo <= 0xDFFF) {
                                cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00);
                            } else {
                                cp = 0xFFFD;
                            }
                        } else {
                            cp = 0xFFFD;
                        }
                    } else if (cp >= 0xDC00 && cp <= 0xDFFF) {
                        cp = 0xFFFD;
                    }
                    put_utf8(out, cp);
                    break;
                }
                default: fail("bad escape");
            }
        }
    }
};

// Appends `s` as a JSON string. Invalid UTF-8 (a token can be part of a
// character) becomes U+FFFD so the output is always valid JSON.
static void put_str(std::string & out, const std::string & s) {
    out += '"';
    size_t i = 0, n = s.size();
    while (i < n) {
        unsigned char c = (unsigned char) s[i];
        if (c < 0x80) {
            switch (c) {
                case '"': out += "\\\""; break;
                case '\\': out += "\\\\"; break;
                case '\n': out += "\\n"; break;
                case '\r': out += "\\r"; break;
                case '\t': out += "\\t"; break;
                default:
                    if (c < 0x20 || c == 0x7F) {
                        char b[8];
                        snprintf(b, sizeof b, "\\u%04x", c);
                        out += b;
                    } else {
                        out += (char) c;
                    }
            }
            i++;
            continue;
        }
        int len = (c >= 0xF0 && c <= 0xF4) ? 4 : (c >= 0xE0) ? 3 : (c >= 0xC2 && c < 0xE0) ? 2 : 0;
        bool ok = len > 0 && i + len <= n;
        uint32_t cp = 0;
        if (ok) {
            cp = len == 2 ? (c & 0x1F) : len == 3 ? (c & 0x0F) : (c & 0x07);
            for (int k = 1; k < len; k++) {
                unsigned char cc = (unsigned char) s[i + k];
                if ((cc & 0xC0) != 0x80) {
                    ok = false;
                    break;
                }
                cp = (cp << 6) | (cc & 0x3F);
            }
            if (ok) {
                // Overlong forms, surrogates and values past U+10FFFF are invalid.
                if ((len == 3 && cp < 0x800) || (len == 4 && (cp < 0x10000 || cp > 0x10FFFF)) ||
                    (cp >= 0xD800 && cp <= 0xDFFF)) {
                    ok = false;
                }
            }
        }
        if (ok) {
            out.append(s, i, len);
            i += len;
        } else {
            out += "\xEF\xBF\xBD";
            i++;
        }
    }
    out += '"';
}

static void put_num(std::string & out, double v) {
    if (!std::isfinite(v)) {
        out += "0";
        return;
    }
    char b[32];
    snprintf(b, sizeof b, "%.6g", v);
    out += b;
}

}  // namespace json

static void emit_result(const std::string & body) {
    std::lock_guard<std::mutex> lock(g_out_mutex);
    if (g_out_done) {
        return;
    }
    fwrite(body.data(), 1, body.size(), stdout);
    fputc('\n', stdout);
    fflush(stdout);
    g_out_done = true;
}

static void emit_error(const std::string & message) {
    std::string out = "{\"error\":";
    json::put_str(out, message);
    out += "}";
    emit_result(out);
}

// Request field helpers.
static const json::Value & need(const json::Value & obj, const char * key) {
    const json::Value * v = obj.find(key);
    if (v == nullptr || v->is_null()) {
        throw BadRequest(std::string("the request is missing \"") + key + "\"");
    }
    return *v;
}
static std::string need_str(const json::Value & obj, const char * key) {
    const json::Value & v = need(obj, key);
    if (v.kind != json::Value::Kind::String) {
        throw BadRequest(std::string("\"") + key + "\" must be text");
    }
    return v.str;
}
static double opt_num(const json::Value & obj, const char * key, double dflt) {
    const json::Value * v = obj.find(key);
    if (v == nullptr || v->is_null()) {
        return dflt;
    }
    if (v->kind != json::Value::Kind::Number) {
        throw BadRequest(std::string("\"") + key + "\" must be a number");
    }
    return v->num;
}
static std::vector<std::string> need_str_list(const json::Value & obj, const char * key) {
    const json::Value & v = need(obj, key);
    if (v.kind != json::Value::Kind::Array) {
        throw BadRequest(std::string("\"") + key + "\" must be a list of texts");
    }
    std::vector<std::string> out;
    for (const auto & e : v.arr) {
        if (e.kind != json::Value::Kind::String) {
            throw BadRequest(std::string("\"") + key + "\" must be a list of texts");
        }
        out.push_back(e.str);
    }
    return out;
}

// ---------------------------------------------------------------------------
// GGUF weights read straight from the model file (memory-mapped, shared with
// the copy libllama maps, so no extra RAM beyond the page cache).

struct GgufWeights {
    MappedFile file;
    gguf_context * g = nullptr;
    ggml_context * meta = nullptr;

    std::string arch;
    float eps = 1e-6f;

    std::vector<float> norm;  // output_norm.weight, as f32

    const uint8_t * out = nullptr;  // output matrix rows (n_embd each)
    ggml_type out_type = GGML_TYPE_F32;
    int64_t out_rows = 0;
    size_t out_row_bytes = 0;
    bool tied = false;

    const uint8_t * emb = nullptr;  // token_embd.weight rows
    ggml_type emb_type = GGML_TYPE_F32;
    int64_t emb_rows = 0;
    size_t emb_row_bytes = 0;

    GgufWeights() = default;
    GgufWeights(const GgufWeights &) = delete;
    GgufWeights & operator=(const GgufWeights &) = delete;

    ~GgufWeights() {
        if (g != nullptr) {
            gguf_free(g);
        }
        if (meta != nullptr) {
            ggml_free(meta);
        }
    }

    const uint8_t * tensor_data(const char * name, ggml_tensor ** t_out) {
        int64_t id = gguf_find_tensor(g, name);
        if (id < 0) {
            return nullptr;
        }
        ggml_tensor * t = ggml_get_tensor(meta, name);
        if (t == nullptr) {
            return nullptr;
        }
        size_t off = gguf_get_data_offset(g) + gguf_get_tensor_offset(g, id);
        size_t bytes = ggml_nbytes(t);
        if (off + bytes > file.size || off + bytes < off) {
            throw RunFailed(std::string("the model file looks cut short (") + name + " runs past its end)");
        }
        *t_out = t;
        return file.data + off;
    }

    void open(const std::string & path, int64_t n_embd) {
        gguf_init_params p = { /*no_alloc =*/ true, /*ctx =*/ &meta };
        g = gguf_init_from_file(path.c_str(), p);
        if (g == nullptr) {
            throw RunFailed("could not read the model file's table of contents (GGUF)");
        }
        int64_t k = gguf_find_key(g, "general.architecture");
        if (k >= 0 && gguf_get_kv_type(g, k) == GGUF_TYPE_STRING) {
            arch = gguf_get_val_str(g, k);
        }
        std::string eps_key = arch + ".attention.layer_norm_rms_epsilon";
        k = gguf_find_key(g, eps_key.c_str());
        if (k >= 0 && gguf_get_kv_type(g, k) == GGUF_TYPE_FLOAT32) {
            eps = gguf_get_val_f32(g, k);
        } else {
            check_line("no %s in the model file; using 1e-6", eps_key.c_str());
        }

        file.open(path);

        ggml_tensor * t = nullptr;
        const uint8_t * nd = tensor_data("output_norm.weight", &t);
        if (nd == nullptr) {
            throw RunFailed("this model file has no final norm (output_norm.weight), so the logit lens cannot run "
                            "(split model files are not supported yet)");
        }
        if (t->ne[0] != n_embd || ggml_nrows(t) != 1) {
            throw RunFailed("the model's final norm has an unexpected shape");
        }
        norm.resize((size_t) n_embd);
        to_f32(t->type, nd, norm.data(), n_embd);

        ggml_tensor * te = nullptr;
        emb = tensor_data("token_embd.weight", &te);
        if (emb != nullptr) {
            if (te->ne[0] != n_embd) {
                throw RunFailed("the model's word table (token_embd) has an unexpected shape");
            }
            emb_type = te->type;
            emb_rows = te->ne[1];
            emb_row_bytes = te->nb[1];
        }

        ggml_tensor * to = nullptr;
        out = tensor_data("output.weight", &to);
        if (out != nullptr) {
            out_type = to->type;
            out_rows = to->ne[1];
            out_row_bytes = to->nb[1];
            if (to->ne[0] != n_embd) {
                throw RunFailed("the model's output matrix has an unexpected shape");
            }
        } else if (emb != nullptr) {
            tied = true;
            out = emb;
            out_type = emb_type;
            out_rows = emb_rows;
            out_row_bytes = emb_row_bytes;
        } else {
            throw RunFailed("this model file has no output matrix (output.weight or token_embd.weight)");
        }
        if (ggml_get_type_traits_cpu(out_type) == nullptr || ggml_get_type_traits(out_type)->to_float == nullptr) {
            throw RunFailed(std::string("the output matrix uses a number format this tool cannot read (") +
                            ggml_type_name(out_type) + ")");
        }
    }

    static void to_f32(ggml_type type, const void * src, float * dst, int64_t n) {
        if (type == GGML_TYPE_F32) {
            memcpy(dst, src, (size_t) n * sizeof(float));
            return;
        }
        const ggml_type_traits * tr = ggml_get_type_traits(type);
        if (tr == nullptr || tr->to_float == nullptr) {
            throw RunFailed(std::string("cannot read numbers stored as ") + ggml_type_name(type));
        }
        tr->to_float(src, dst, n);
    }

    // Input embedding of one token (fallback when the graph's own embedding
    // tensor was not captured).
    bool embedding(int32_t token, float * dst, int64_t n_embd) const {
        if (emb == nullptr || token < 0 || token >= emb_rows) {
            return false;
        }
        to_f32(emb_type, emb + (size_t) token * emb_row_bytes, dst, n_embd);
        return true;
    }
};

// RMS norm with the model's final norm weight.
static void final_norm(const float * x, float * y, int64_t n, const std::vector<float> & w, float eps) {
    double ss = 0;
    for (int64_t i = 0; i < n; i++) {
        ss += (double) x[i] * x[i];
    }
    float scale = (float) (1.0 / std::sqrt(ss / (double) n + eps));
    for (int64_t i = 0; i < n; i++) {
        y[i] = x[i] * scale * w[(size_t) i];
    }
}

// logits[m * rows + v] = output_row(v) . q(m) for M query vectors, threaded
// over the vocabulary. Each output row is read once for all queries.
static std::vector<float> project_vocab(const GgufWeights & w, const std::vector<float> & q, int M, int64_t n_embd) {
    const ggml_type_traits_cpu * tc = ggml_get_type_traits_cpu(w.out_type);
    const int64_t rows = w.out_rows;
    std::vector<float> logits((size_t) M * (size_t) rows);

    const bool fast = tc != nullptr && tc->vec_dot != nullptr;
    const ggml_type qt = fast ? tc->vec_dot_type : GGML_TYPE_F32;
    const size_t q_bytes = ggml_row_size(qt, n_embd);
    std::vector<uint8_t> qbuf((size_t) M * q_bytes + 64);
    uint8_t * qbase = (uint8_t *) (((uintptr_t) qbuf.data() + 63) & ~(uintptr_t) 63);
    for (int m = 0; m < M; m++) {
        const float * src = q.data() + (size_t) m * n_embd;
        uint8_t * dst = qbase + (size_t) m * q_bytes;
        if (qt == GGML_TYPE_F32) {
            memcpy(dst, src, (size_t) n_embd * sizeof(float));
        } else {
            const ggml_type_traits_cpu * qtc = ggml_get_type_traits_cpu(qt);
            if (qtc == nullptr || qtc->from_float == nullptr) {
                throw RunFailed("cannot prepare numbers for the output matrix");
            }
            qtc->from_float(src, dst, n_embd);
        }
    }

    unsigned hw = std::thread::hardware_concurrency();
    int n_threads = (int) std::max(1u, std::min(hw == 0 ? 4u : hw, 16u));
    std::vector<std::thread> pool;
    for (int ti = 0; ti < n_threads; ti++) {
        pool.emplace_back([&, ti]() {
            int64_t start = rows * ti / n_threads;
            int64_t end = rows * (ti + 1) / n_threads;
            std::vector<float> row_f32;
            if (!fast) {
                row_f32.resize((size_t) n_embd);
            }
            for (int64_t v = start; v < end; v++) {
                const uint8_t * row = w.out + (size_t) v * w.out_row_bytes;
                if (fast) {
                    for (int m = 0; m < M; m++) {
                        float s = 0;
                        tc->vec_dot((int) n_embd, &s, 0, row, 0, qbase + (size_t) m * q_bytes, 0, 1);
                        logits[(size_t) m * rows + v] = s;
                    }
                } else {
                    GgufWeights::to_f32(w.out_type, row, row_f32.data(), n_embd);
                    for (int m = 0; m < M; m++) {
                        const float * qq = (const float *) (qbase + (size_t) m * q_bytes);
                        double s = 0;
                        for (int64_t i = 0; i < n_embd; i++) {
                            s += (double) row_f32[(size_t) i] * qq[i];
                        }
                        logits[(size_t) m * rows + v] = (float) s;
                    }
                }
            }
        });
    }
    for (auto & t : pool) {
        t.join();
    }
    return logits;
}

// ---------------------------------------------------------------------------
// Layer capture through the eval callback.

struct Capture {
    int n_layer = 0;
    int64_t n_embd = 0;
    bool sum_mode = false;  // steer: sum every row; scan: keep the rows in `keep`

    // Tokens whose rows are kept (scan) and the batch's outputs, ascending.
    // The last layer only has rows for the outputs (llama.cpp crops it).
    std::vector<int> outputs;
    std::map<int, int> slot_of;  // token index -> slot in `rows`

    // Index 0 = input embedding, L + 1 = l_out-L.
    std::vector<std::vector<float>> rows;  // [n_layer + 1][slot * n_embd]
    std::vector<std::vector<char>> have;   // [n_layer + 1][slot]
    std::vector<int> seen;                 // tokens seen so far per index (this decode)
    int out_seen = 0;                      // last-layer rows seen (this decode)

    // Sum mode.
    std::vector<std::vector<double>> sum;  // [n_layer + 1][n_embd]
    std::vector<int64_t> count;
    std::vector<double> norm_sum;

    std::vector<float> tmp;
    bool shape_warned = false;

    void init(int layers, int64_t embd) {
        n_layer = layers;
        n_embd = embd;
        rows.assign((size_t) n_layer + 1, {});
        have.assign((size_t) n_layer + 1, {});
        seen.assign((size_t) n_layer + 1, 0);
        sum.assign((size_t) n_layer + 1, std::vector<double>((size_t) n_embd, 0.0));
        count.assign((size_t) n_layer + 1, 0);
        norm_sum.assign((size_t) n_layer + 1, 0.0);
    }

    void start_decode(const std::vector<int> & outs) {
        outputs = outs;
        std::fill(seen.begin(), seen.end(), 0);
        out_seen = 0;
        if (!sum_mode) {
            slot_of.clear();
            for (size_t s = 0; s < outputs.size(); s++) {
                slot_of[outputs[s]] = (int) s;
            }
            for (int i = 0; i <= n_layer; i++) {
                rows[(size_t) i].assign(outputs.size() * (size_t) n_embd, 0.0f);
                have[(size_t) i].assign(outputs.size(), 0);
            }
        } else {
            for (int i = 0; i <= n_layer; i++) {
                std::fill(sum[(size_t) i].begin(), sum[(size_t) i].end(), 0.0);
                count[(size_t) i] = 0;
                norm_sum[(size_t) i] = 0;
            }
        }
    }

    // -1: not ours; 0: input embedding; L + 1: l_out-L.
    int index_for(const char * name) const {
        if (strcmp(name, "model.input_embed") == 0) {
            return 0;
        }
        if (strncmp(name, "l_out-", 6) != 0) {
            return -1;
        }
        const char * p = name + 6;
        if (*p == '\0') {
            return -1;
        }
        int v = 0;
        for (; *p; p++) {
            if (*p < '0' || *p > '9') {
                return -1;
            }
            v = v * 10 + (*p - '0');
            if (v > 100000) {
                return -1;
            }
        }
        return v < n_layer ? v + 1 : -1;
    }

    void take(ggml_tensor * t, int idx) {
        if (t->type != GGML_TYPE_F32 || t->ne[0] != n_embd || t->ne[2] != 1 || t->ne[3] != 1 || !ggml_is_contiguous(t)) {
            if (!shape_warned) {
                check_line("skipped %s: unexpected shape or type", t->name);
                shape_warned = true;
            }
            return;
        }
        const int64_t nrows = t->ne[1];
        if (nrows == 0) {
            return;
        }
        tmp.resize((size_t) (nrows * n_embd));
        ggml_backend_tensor_get(t, tmp.data(), 0, (size_t) nrows * (size_t) n_embd * sizeof(float));
        const bool last = idx == n_layer;
        for (int64_t r = 0; r < nrows; r++) {
            int token;
            if (last) {
                if (out_seen >= (int) outputs.size()) {
                    return;
                }
                token = outputs[(size_t) out_seen++];
            } else {
                token = seen[(size_t) idx] + (int) r;
            }
            const float * row = tmp.data() + (size_t) r * (size_t) n_embd;
            if (sum_mode) {
                double nn = 0;
                std::vector<double> & s = sum[(size_t) idx];
                for (int64_t i = 0; i < n_embd; i++) {
                    s[(size_t) i] += row[i];
                    nn += (double) row[i] * row[i];
                }
                norm_sum[(size_t) idx] += std::sqrt(nn);
                count[(size_t) idx]++;
            } else {
                auto it = slot_of.find(token);
                if (it == slot_of.end()) {
                    continue;
                }
                memcpy(rows[(size_t) idx].data() + (size_t) it->second * (size_t) n_embd, row,
                       (size_t) n_embd * sizeof(float));
                have[(size_t) idx][(size_t) it->second] = 1;
            }
        }
        if (!last) {
            seen[(size_t) idx] += (int) nrows;
        }
    }
};

static bool eval_cb(ggml_tensor * t, bool ask, void * user_data) {
    Capture * c = (Capture *) user_data;
    int idx = c->index_for(t->name);
    if (ask) {
        return idx >= 0;
    }
    if (idx >= 0) {
        c->take(t, idx);
    }
    return true;
}

// ---------------------------------------------------------------------------
// Model and context

struct Brain {
    llama_model * model = nullptr;
    llama_context * ctx = nullptr;
    const llama_vocab * vocab = nullptr;
    int n_layer = 0;
    int64_t n_embd = 0;
    std::string arch;
    Capture cap;

    ~Brain() {
        if (ctx != nullptr) {
            llama_free(ctx);
        }
        if (model != nullptr) {
            llama_model_free(model);
        }
    }

    void load(const std::string & path, int gpu_layers) {
        if (!is_regular_file(path)) {
            throw BadRequest("the model file was not found: " + path);
        }
        progress("Loading the model into memory");
        llama_model_params mp = llama_model_default_params();
        mp.n_gpu_layers = gpu_layers < 0 ? 999 : gpu_layers;
        // No extra CPU weight buffers (repack, AMX). On Windows PCs with AMX (the
        // ggml-cpu-sapphirerapids.dll variant) llama.cpp b11476 allocates the AMX
        // buffer with _aligned_malloc and releases it with free(), which corrupts the
        // heap when the model is freed (exit code 0xC0000374).
        mp.use_extra_bufts = false;
        model = llama_model_load_from_file(path.c_str(), mp);
        if (model == nullptr) {
            throw RunFailed("the model could not be loaded (the file may be damaged, or this build of the engine "
                            "does not support this model)");
        }
        vocab = llama_model_get_vocab(model);
        n_layer = llama_model_n_layer(model);
        n_embd = llama_model_n_embd(model);
        char buf[256];
        if (llama_model_meta_val_str(model, "general.architecture", buf, sizeof buf) > 0) {
            arch = buf;
        }
        if (n_layer <= 1 || n_embd <= 0) {
            throw RunFailed("the model reports no layers");
        }
    }

    void make_context(int n_ctx, int n_outputs_max) {
        cap.init(n_layer, n_embd);
        llama_context_params cp = llama_context_default_params();
        cp.n_ctx = (uint32_t) n_ctx;
        cp.n_batch = (uint32_t) n_ctx;
        cp.n_ubatch = (uint32_t) std::min(n_ctx, 512);
        cp.n_seq_max = 1;
        cp.n_outputs_max = (uint32_t) std::max(1, n_outputs_max);
        cp.cb_eval = eval_cb;
        cp.cb_eval_user_data = &cap;
        cp.no_perf = true;
        unsigned hw = std::thread::hardware_concurrency();
        cp.n_threads = (int32_t) std::max(1u, std::min(hw == 0 ? 4u : hw, 8u));
        cp.n_threads_batch = cp.n_threads;
        ctx = llama_init_from_model(model, cp);
        if (ctx == nullptr) {
            throw RunFailed("could not set up the model's working memory (there may not be enough free memory)");
        }
    }

    std::vector<llama_token> tokenize(const std::string & text, bool parse_special) const {
        bool add_bos = llama_vocab_get_add_bos(vocab);
        if (add_bos && parse_special) {
            // Rendered chat templates usually start with the BOS text already.
            llama_token bos = llama_vocab_bos(vocab);
            char piece[64];
            int n = llama_token_to_piece(vocab, bos, piece, sizeof piece, 0, true);
            if (n > 0 && text.compare(0, (size_t) n, piece, (size_t) n) == 0) {
                add_bos = false;
            }
        }
        if (text.size() > 64u * 1024 * 1024) {
            throw BadRequest("the text is too long");
        }
        int32_t cap_n = (int32_t) text.size() + 8;
        std::vector<llama_token> toks((size_t) cap_n);
        int32_t n = llama_tokenize(vocab, text.data(), (int32_t) text.size(), toks.data(), cap_n, add_bos, parse_special);
        if (n < 0) {
            toks.resize((size_t) -n);
            n = llama_tokenize(vocab, text.data(), (int32_t) text.size(), toks.data(), -n, add_bos, parse_special);
        }
        if (n < 0) {
            throw RunFailed("the text could not be split into tokens");
        }
        toks.resize((size_t) n);
        return toks;
    }

    std::string piece(llama_token t) const {
        char buf[256];
        int n = llama_token_to_piece(vocab, t, buf, sizeof buf, 0, true);
        if (n < 0) {
            std::string big((size_t) -n, '\0');
            n = llama_token_to_piece(vocab, t, &big[0], -n, 0, true);
            return n > 0 ? big.substr(0, (size_t) n) : std::string();
        }
        return std::string(buf, (size_t) n);
    }

    // One pass over `toks` with logits for `outputs` (ascending token indices).
    void decode(const std::vector<llama_token> & toks, const std::vector<int> & outputs) {
        llama_memory_clear(llama_get_memory(ctx), true);
        cap.start_decode(outputs);
        llama_batch batch = llama_batch_init((int32_t) toks.size(), 0, 1);
        std::set<int> outs(outputs.begin(), outputs.end());
        for (size_t i = 0; i < toks.size(); i++) {
            batch.token[i] = toks[i];
            batch.pos[i] = (llama_pos) i;
            batch.n_seq_id[i] = 1;
            batch.seq_id[i][0] = 0;
            batch.logits[i] = outs.count((int) i) ? 1 : 0;
        }
        batch.n_tokens = (int32_t) toks.size();
        int rc = llama_decode(ctx, batch);
        llama_batch_free(batch);
        if (rc != 0) {
            throw RunFailed("the model could not process the text (llama_decode returned " + std::to_string(rc) + ")");
        }
        llama_synchronize(ctx);
    }
};

// ---------------------------------------------------------------------------
// Control vectors (brain dials)

struct DialFile {
    std::vector<float> data;  // (n_layer - 1) * n_embd, layer 1 first (llama_set_adapter_cvec layout)
    int start = 1;
    int end = 0;
};

// Reads a control vector written by `steer` (or llama.cpp's cvector-generator),
// scaled by `strength`, keeping only its recommended layers when it names them.
static DialFile read_dial(const std::string & path, float strength, const Brain & b) {
    ggml_context * dctx = nullptr;
    gguf_init_params p = { /*no_alloc =*/ false, /*ctx =*/ &dctx };
    gguf_context * g = gguf_init_from_file(path.c_str(), p);
    if (g == nullptr) {
        throw BadRequest("a brain dial file could not be read: " + path);
    }
    DialFile out;
    out.data.assign((size_t) (b.n_layer - 1) * (size_t) b.n_embd, 0.0f);
    out.start = 1;
    out.end = b.n_layer - 1;
    auto get_i32 = [&](const char * key, int dflt) {
        int64_t k = gguf_find_key(g, key);
        if (k >= 0 && gguf_get_kv_type(g, k) == GGUF_TYPE_INT32) {
            return (int) gguf_get_val_i32(g, k);
        }
        return dflt;
    };
    int64_t hk = gguf_find_key(g, "controlvector.model_hint");
    std::string hint = (hk >= 0 && gguf_get_kv_type(g, hk) == GGUF_TYPE_STRING) ? gguf_get_val_str(g, hk) : "";
    out.start = std::max(1, get_i32("lah.layer_start", 1));
    out.end = std::min(b.n_layer - 1, get_i32("lah.layer_end", b.n_layer - 1));
    std::string err;
    int64_t nt = gguf_get_n_tensors(g);
    for (int64_t i = 0; i < nt && err.empty(); i++) {
        std::string name = gguf_get_tensor_name(g, i);
        if (name.rfind("direction.", 0) != 0) {
            continue;
        }
        int layer = atoi(name.c_str() + 10);
        ggml_tensor * t = ggml_get_tensor(dctx, name.c_str());
        if (t == nullptr || t->type != GGML_TYPE_F32 || ggml_n_dims(t) != 1) {
            err = "a brain dial file has a damaged direction tensor";
            break;
        }
        if (ggml_nelements(t) != b.n_embd) {
            err = "this brain dial was built for a different model (its size does not match)";
            break;
        }
        if (layer < out.start || layer > out.end || layer >= b.n_layer) {
            continue;
        }
        const float * src = (const float *) t->data;
        float * dst = out.data.data() + (size_t) (layer - 1) * (size_t) b.n_embd;
        for (int64_t j = 0; j < b.n_embd; j++) {
            dst[j] = src[j] * strength;
        }
    }
    gguf_free(g);
    ggml_free(dctx);
    if (!err.empty()) {
        throw BadRequest(err);
    }
    if (!hint.empty() && !b.arch.empty() && hint != b.arch) {
        throw BadRequest("this brain dial was built for a different kind of model (" + hint + ", not " + b.arch + ")");
    }
    return out;
}

static void write_dial(const std::string & path, const Brain & b, const std::vector<std::vector<float>> & dirs,
                       int start, int end, float recommended, int n_pos, int n_neg) {
    gguf_context * g = gguf_init_empty();
    gguf_set_val_str(g, "general.architecture", "controlvector");
    gguf_set_val_str(g, "controlvector.model_hint", b.arch.c_str());
    gguf_set_val_i32(g, "controlvector.layer_count", b.n_layer - 1);
    gguf_set_val_str(g, "lah.tool", LAH_BRAIN_VERSION);
    gguf_set_val_i32(g, "lah.layer_start", start);
    gguf_set_val_i32(g, "lah.layer_end", end);
    gguf_set_val_f32(g, "lah.recommended_strength", recommended);
    gguf_set_val_i32(g, "lah.n_positive", n_pos);
    gguf_set_val_i32(g, "lah.n_negative", n_neg);

    size_t mem = (size_t) (b.n_layer + 1) * ((size_t) b.n_embd * sizeof(float) + ggml_tensor_overhead()) + 1024;
    ggml_init_params ip = { mem, nullptr, false };
    ggml_context * tctx = ggml_init(ip);
    if (tctx == nullptr) {
        gguf_free(g);
        throw RunFailed("out of memory while saving the dial");
    }
    // direction.L is added to the output of layer L (llama.cpp has no slot for layer 0).
    for (int L = 1; L < b.n_layer; L++) {
        ggml_tensor * t = ggml_new_tensor_1d(tctx, GGML_TYPE_F32, b.n_embd);
        ggml_format_name(t, "direction.%d", L);
        memcpy(t->data, dirs[(size_t) L].data(), (size_t) b.n_embd * sizeof(float));
        gguf_add_tensor(g, t);
    }
    std::string tmp = path + ".tmp";
    bool ok = gguf_write_to_file(g, tmp.c_str(), false);
    gguf_free(g);
    ggml_free(tctx);
    if (!ok) {
        remove_file(tmp);
        throw RunFailed("could not write the dial file: " + path);
    }
    std::string move_err;
    if (!replace_file(tmp, path, move_err)) {
        remove_file(tmp);
        throw RunFailed("could not save the dial file: " + path + " (" + move_err + ")");
    }
}

// ---------------------------------------------------------------------------
// Chat rendering (optional "chat" field of a scan request).

static std::string render_chat(const Brain & b, const std::string & user, const std::string & answer, bool thinking) {
    const char * tmpl = llama_model_chat_template(b.model, nullptr);
    llama_chat_message msg = { "user", user.c_str() };
    std::vector<char> buf(user.size() * 2 + 4096);
    int32_t n = llama_chat_apply_template(tmpl, &msg, 1, true, buf.data(), (int32_t) buf.size());
    if (n > (int32_t) buf.size()) {
        buf.resize((size_t) n + 1);
        n = llama_chat_apply_template(tmpl, &msg, 1, true, buf.data(), (int32_t) buf.size());
    }
    if (n < 0) {
        throw RunFailed("this model's chat format is not one the brain scan knows; pass the exact text instead");
    }
    std::string out(buf.data(), (size_t) n);
    // Templates with a thinking switch (Qwen 3 and 3.5) open the answer with a
    // thinking block; the built-in renderer does not add it.
    if (tmpl != nullptr && strstr(tmpl, "enable_thinking") != nullptr && strstr(tmpl, "<think>") != nullptr) {
        out += thinking ? "<think>\n" : "<think>\n\n</think>\n\n";
    }
    out += answer;
    return out;
}

// ---------------------------------------------------------------------------
// scan

static std::string cmd_scan(const json::Value & req) {
    auto t0 = std::chrono::steady_clock::now();
    const std::string model_path = need_str(req, "model_path");
    int top_k = (int) opt_num(req, "top_k", 5);
    if (top_k < 1 || top_k > MAX_TOP_K) {
        throw BadRequest("top_k must be between 1 and " + std::to_string(MAX_TOP_K));
    }
    int gpu_layers = (int) opt_num(req, "gpu_layers", -1);

    const json::Value * chat = req.find("chat");
    std::string text;
    if (chat == nullptr || chat->is_null()) {
        text = need_str(req, "text");
        if (text.empty()) {
            throw BadRequest("there is no text to scan");
        }
    } else if (chat->kind != json::Value::Kind::Object) {
        throw BadRequest("\"chat\" must be an object");
    }

    std::vector<int> want_positions;
    const json::Value * pos = req.find("positions");
    if (pos != nullptr && !pos->is_null()) {
        if (pos->kind != json::Value::Kind::Array) {
            throw BadRequest("\"positions\" must be a list of numbers");
        }
        for (const auto & p : pos->arr) {
            if (p.kind != json::Value::Kind::Number || p.num < 0 || p.num != std::floor(p.num)) {
                throw BadRequest("\"positions\" must be whole numbers, 0 or more");
            }
            want_positions.push_back((int) std::min(p.num, 1e9));
        }
        if (want_positions.size() > (size_t) MAX_LENS_POSITIONS) {
            throw BadRequest("at most " + std::to_string(MAX_LENS_POSITIONS) + " positions can be looked at in one scan");
        }
    }

    std::vector<std::pair<std::string, float>> dials;
    const json::Value * dv = req.find("dials");
    if (dv != nullptr && !dv->is_null()) {
        if (dv->kind != json::Value::Kind::Array) {
            throw BadRequest("\"dials\" must be a list of [file, strength] pairs");
        }
        for (const auto & d : dv->arr) {
            if (d.kind != json::Value::Kind::Array || d.arr.size() != 2 || d.arr[0].kind != json::Value::Kind::String ||
                d.arr[1].kind != json::Value::Kind::Number) {
                throw BadRequest("\"dials\" must be a list of [file, strength] pairs");
            }
            if (std::fabs(d.arr[1].num) > 8) {
                throw BadRequest("a dial strength must be between -8 and 8");
            }
            dials.emplace_back(d.arr[0].str, (float) d.arr[1].num);
        }
    }

    Brain b;
    b.load(model_path, gpu_layers);
    if (chat != nullptr && !chat->is_null()) {
        std::string user = need_str(*chat, "user");
        const json::Value * a = chat->find("answer_so_far");
        std::string answer = (a != nullptr && a->kind == json::Value::Kind::String) ? a->str : "";
        const json::Value * th = chat->find("thinking");
        bool thinking = th != nullptr && th->kind == json::Value::Kind::Bool && th->b;
        if (user.empty()) {
            throw BadRequest("there is no message to scan");
        }
        text = render_chat(b, user, answer, thinking);
    }

    std::vector<llama_token> toks = b.tokenize(text, true);
    const int n = (int) toks.size();
    if (n == 0) {
        throw BadRequest("the text has no tokens");
    }
    if (n > MAX_TOKENS) {
        throw BadRequest("the text is " + std::to_string(n) + " tokens long; the brain scan looks at " +
                         std::to_string(MAX_TOKENS) + " at most");
    }
    progress("Read your text: %d pieces (tokens)", n);

    std::vector<int> lens_pos;
    if (want_positions.empty()) {
        lens_pos.push_back(n - 1);
    } else {
        for (int p : want_positions) {
            if (p >= n) {
                throw BadRequest("position " + std::to_string(p) + " is past the end of the text (" + std::to_string(n) +
                                 " tokens)");
            }
            if (std::find(lens_pos.begin(), lens_pos.end(), p) == lens_pos.end()) {
                lens_pos.push_back(p);
            }
        }
    }
    const int act_from = std::max(0, n - ACTIVITY_TOKENS);
    std::set<int> out_set(lens_pos.begin(), lens_pos.end());
    for (int t = act_from; t < n; t++) {
        out_set.insert(t);
    }
    std::vector<int> outputs(out_set.begin(), out_set.end());

    GgufWeights w;
    w.open(model_path, b.n_embd);

    int n_ctx = ((n + 1 + 255) / 256) * 256;
    b.make_context(n_ctx, (int) outputs.size());

    std::vector<std::string> notes;
    if (!dials.empty()) {
        std::vector<float> sum((size_t) (b.n_layer - 1) * (size_t) b.n_embd, 0.0f);
        int lo = b.n_layer, hi = 0;
        for (const auto & d : dials) {
            DialFile f = read_dial(d.first, d.second, b);
            for (size_t i = 0; i < sum.size(); i++) {
                sum[i] += f.data[i];
            }
            lo = std::min(lo, f.start);
            hi = std::max(hi, f.end);
        }
        if (hi >= lo) {
            int rc = llama_set_adapter_cvec(b.ctx, sum.data(), sum.size(), (int32_t) b.n_embd, lo, hi);
            if (rc != 0) {
                throw RunFailed("the brain dials could not be applied to this model");
            }
        }
        notes.push_back("Brain dials were on during this scan, so these numbers include their push.");
    }

    progress("Running the model and recording each of its %d layers", b.n_layer);
    b.decode(toks, outputs);

    const Capture & c = b.cap;
    const int64_t E = b.n_embd;
    // Every layer must have every kept row.
    for (int i = 1; i <= b.n_layer; i++) {
        for (size_t s = 0; s < outputs.size(); s++) {
            if (!c.have[(size_t) i][s]) {
                throw RunFailed("the model did not expose its layer outputs (l_out-" + std::to_string(i - 1) +
                                "); this kind of model is not supported by the brain scan yet");
            }
        }
    }
    // Input embedding: from the graph, else from the model file.
    std::vector<float> embd = c.rows[0];
    bool embd_from_file = false;
    for (size_t s = 0; s < outputs.size(); s++) {
        if (!c.have[0][s]) {
            if (!w.embedding(toks[(size_t) outputs[s]], embd.data() + s * (size_t) E, E)) {
                throw RunFailed("could not read the input embedding for the activity map");
            }
            embd_from_file = true;
        }
    }
    if (embd_from_file) {
        check_line("input embedding read from the model file (graph tensor not seen)");
    }
    auto row_of = [&](int idx, int token) -> const float * {
        size_t s = (size_t) (std::lower_bound(outputs.begin(), outputs.end(), token) - outputs.begin());
        return idx == 0 ? embd.data() + s * (size_t) E : c.rows[(size_t) idx].data() + s * (size_t) E;
    };

    // Activity.
    std::vector<std::vector<float>> activity((size_t) b.n_layer);
    for (int L = 0; L < b.n_layer; L++) {
        for (int t = act_from; t < n; t++) {
            const float * prev = row_of(L, t);
            const float * cur = row_of(L + 1, t);
            double dd = 0, pp = 0;
            for (int64_t i = 0; i < E; i++) {
                double d = (double) cur[i] - prev[i];
                dd += d * d;
                pp += (double) prev[i] * prev[i];
            }
            double a = std::sqrt(dd) / std::max(std::sqrt(pp), 1e-6);
            activity[(size_t) L].push_back((float) std::min(1.0, std::max(0.0, a)));
        }
    }

    // Logit lens.
    progress("Working out what each layer would say next (logit lens)");
    const int M = (int) lens_pos.size() * b.n_layer;
    std::vector<float> q((size_t) M * (size_t) E);
    for (size_t pi = 0; pi < lens_pos.size(); pi++) {
        for (int L = 0; L < b.n_layer; L++) {
            final_norm(row_of(L + 1, lens_pos[pi]), q.data() + ((size_t) pi * b.n_layer + L) * (size_t) E, E, w.norm, w.eps);
        }
    }
    std::vector<float> logits = project_vocab(w, q, M, E);
    const int64_t V = w.out_rows;
    const int64_t n_vocab = std::min<int64_t>(V, llama_vocab_n_tokens(b.vocab));

    struct Top {
        int id;
        float prob;
    };
    auto top_of = [&](int m, int k) {
        const float * lg = logits.data() + (size_t) m * (size_t) V;
        float mx = -INFINITY;
        for (int64_t v = 0; v < n_vocab; v++) {
            mx = std::max(mx, lg[v]);
        }
        double z = 0;
        for (int64_t v = 0; v < n_vocab; v++) {
            z += std::exp((double) lg[v] - mx);
        }
        std::vector<int> idx;
        idx.reserve((size_t) k + 1);
        for (int64_t v = 0; v < n_vocab; v++) {
            if ((int) idx.size() < k || lg[v] > lg[idx.back()]) {
                auto it = std::upper_bound(idx.begin(), idx.end(), (int) v,
                                           [&](int a, int bb) { return lg[a] > lg[bb]; });
                idx.insert(it, (int) v);
                if ((int) idx.size() > k) {
                    idx.pop_back();
                }
            }
        }
        std::vector<Top> out;
        for (int id : idx) {
            out.push_back({ id, (float) (std::exp((double) lg[id] - mx) / z) });
        }
        return out;
    };

    // Self-check: the last layer's lens must match the model's own prediction.
    bool lens_matches = true;
    for (size_t pi = 0; pi < lens_pos.size(); pi++) {
        const float * real = llama_get_logits_ith(b.ctx, lens_pos[pi]);
        if (real == nullptr) {
            continue;
        }
        int best = 0;
        for (int64_t v = 1; v < n_vocab; v++) {
            if (real[v] > real[best]) {
                best = (int) v;
            }
        }
        auto mine = top_of((int) (pi * (size_t) b.n_layer + (size_t) (b.n_layer - 1)), 1);
        bool same = !mine.empty() && mine[0].id == best;
        check_line("position %d: model predicts %d '%s', last-layer lens says %d", lens_pos[pi], best,
                   b.piece(best).c_str(), mine.empty() ? -1 : mine[0].id);
        lens_matches = lens_matches && same;
    }
    if (!lens_matches) {
        notes.push_back("Warning: at the last layer this view did not match the model's real next word, so the layer "
                        "guesses for this model may be off.");
    }

    // Result.
    std::string out = "{";
    out += "\"n_layers\":" + std::to_string(b.n_layer);
    out += ",\"n_embd\":" + std::to_string(b.n_embd);
    out += ",\"tokens\":[";
    for (int t = 0; t < n; t++) {
        if (t) {
            out += ",";
        }
        json::put_str(out, b.piece(toks[(size_t) t]));
    }
    out += "],\"activity\":[";
    for (int L = 0; L < b.n_layer; L++) {
        if (L) {
            out += ",";
        }
        out += "[";
        for (size_t i = 0; i < activity[(size_t) L].size(); i++) {
            if (i) {
                out += ",";
            }
            json::put_num(out, activity[(size_t) L][i]);
        }
        out += "]";
    }
    out += "],\"activity_from\":" + std::to_string(act_from);
    out += ",\"lens\":[";
    for (size_t pi = 0; pi < lens_pos.size(); pi++) {
        if (pi) {
            out += ",";
        }
        out += "{\"token_index\":" + std::to_string(lens_pos[pi]) + ",\"token\":";
        json::put_str(out, b.piece(toks[(size_t) lens_pos[pi]]));
        out += ",\"layers\":[";
        for (int L = 0; L < b.n_layer; L++) {
            if (L) {
                out += ",";
            }
            out += "{\"layer\":" + std::to_string(L) + ",\"top\":[";
            auto tops = top_of((int) (pi * (size_t) b.n_layer + (size_t) L), top_k);
            for (size_t j = 0; j < tops.size(); j++) {
                if (j) {
                    out += ",";
                }
                out += "{\"text\":";
                json::put_str(out, b.piece(tops[j].id));
                out += ",\"prob\":";
                json::put_num(out, tops[j].prob);
                out += "}";
            }
            out += "]}";
        }
        out += "]}";
    }
    out += "]";
    double secs = std::chrono::duration<double>(std::chrono::steady_clock::now() - t0).count();
    out += ",\"secs\":";
    json::put_num(out, secs);

    notes.insert(notes.begin(),
                 "Activity shows how much each layer changed the model's internal numbers for each word piece. It is "
                 "a measurement of change, not a picture of thoughts or feelings.");
    notes.insert(notes.begin() + 1,
                 "The layer guesses (called a logit lens) show the word the model would predict if it stopped at that "
                 "layer. This is a well-known approximation: it is rough in early layers and matches the real answer "
                 "at the last layer.");
    if (act_from > 0) {
        notes.push_back("The activity map covers the last " + std::to_string(ACTIVITY_TOKENS) + " of " +
                        std::to_string(n) + " pieces (tokens).");
    }
    out += ",\"notes\":[";
    for (size_t i = 0; i < notes.size(); i++) {
        if (i) {
            out += ",";
        }
        json::put_str(out, notes[i]);
    }
    out += "]}";
    progress("Scan finished in %.1f seconds", secs);
    return out;
}

// ---------------------------------------------------------------------------
// steer

static std::string cmd_steer(const json::Value & req) {
    auto t0 = std::chrono::steady_clock::now();
    const std::string model_path = need_str(req, "model_path");
    const std::string out_path = need_str(req, "out_path");
    std::vector<std::string> pos = need_str_list(req, "positive");
    std::vector<std::string> neg = need_str_list(req, "negative");
    int gpu_layers = (int) opt_num(req, "gpu_layers", -1);
    if (pos.empty() || neg.empty()) {
        throw BadRequest("a dial needs at least one example on each side");
    }
    if (pos.size() > (size_t) MAX_DIAL_EXAMPLES || neg.size() > (size_t) MAX_DIAL_EXAMPLES) {
        throw BadRequest("a dial takes at most " + std::to_string(MAX_DIAL_EXAMPLES) + " examples on each side");
    }
    for (const auto * side : { &pos, &neg }) {
        for (const auto & s : *side) {
            if (s.find_first_not_of(" \t\r\n") == std::string::npos) {
                throw BadRequest("an example is empty");
            }
        }
    }
    if (out_path.empty()) {
        throw BadRequest("there is no place to save the dial");
    }

    Brain b;
    b.cap.sum_mode = true;
    b.load(model_path, gpu_layers);
    b.make_context(MAX_DIAL_TEXT_TOKENS + 256, DIAL_LAST_LAYER_ROWS);
    const int64_t E = b.n_embd;
    const int NL = b.n_layer;

    // Per side: mean over texts of each text's mean layer output.
    std::vector<std::vector<double>> mean_pos((size_t) NL + 1, std::vector<double>((size_t) E, 0.0));
    std::vector<std::vector<double>> mean_neg = mean_pos;
    std::vector<double> norm_avg((size_t) NL + 1, 0.0);
    int64_t norm_texts = 0;
    int cut = 0;
    const int total = (int) (pos.size() + neg.size());
    int done = 0;
    for (int side = 0; side < 2; side++) {
        const auto & texts = side == 0 ? pos : neg;
        auto & acc = side == 0 ? mean_pos : mean_neg;
        for (const auto & text : texts) {
            done++;
            progress("Reading example %d of %d", done, total);
            std::vector<llama_token> toks = b.tokenize(text, false);
            if ((int) toks.size() > MAX_DIAL_TEXT_TOKENS) {
                toks.resize((size_t) MAX_DIAL_TEXT_TOKENS);
                cut++;
            }
            if (toks.empty()) {
                throw BadRequest("an example has no tokens");
            }
            const int n = (int) toks.size();
            std::vector<int> outs;
            for (int t = std::max(0, n - DIAL_LAST_LAYER_ROWS); t < n; t++) {
                outs.push_back(t);
            }
            b.decode(toks, outs);
            for (int i = 1; i <= NL; i++) {
                if (b.cap.count[(size_t) i] == 0) {
                    throw RunFailed("the model did not expose its layer outputs (l_out-" + std::to_string(i - 1) +
                                    "); this kind of model is not supported for brain dials yet");
                }
                double inv = 1.0 / (double) b.cap.count[(size_t) i];
                for (int64_t j = 0; j < E; j++) {
                    acc[(size_t) i][(size_t) j] += b.cap.sum[(size_t) i][(size_t) j] * inv;
                }
                norm_avg[(size_t) i] += b.cap.norm_sum[(size_t) i] * inv;
            }
            norm_texts++;
        }
    }

    progress("Comparing the two sets of examples layer by layer");
    // dirs[L] (L = 0..NL-1) = mean(positive) - mean(negative) of l_out-L.
    std::vector<std::vector<float>> dirs((size_t) NL, std::vector<float>((size_t) E, 0.0f));
    std::vector<float> strength((size_t) NL, 0.0f);
    std::vector<double> diff_norm((size_t) NL, 0.0);
    for (int L = 0; L < NL; L++) {
        double ss = 0;
        for (int64_t j = 0; j < E; j++) {
            double d = mean_pos[(size_t) L + 1][(size_t) j] / (double) pos.size() -
                       mean_neg[(size_t) L + 1][(size_t) j] / (double) neg.size();
            dirs[(size_t) L][(size_t) j] = (float) d;
            ss += d * d;
        }
        diff_norm[(size_t) L] = std::sqrt(ss);
        double typical = norm_avg[(size_t) L + 1] / (double) std::max<int64_t>(1, norm_texts);
        strength[(size_t) L] = (float) (diff_norm[(size_t) L] / std::max(typical, 1e-6));
    }

    // Recommended layers: the strongest stretch, away from the first and last
    // few layers (early layers mostly handle spelling, late ones the next word).
    const int skip_lo = std::max(1, (int) std::lround(NL * 0.2));
    const int skip_hi = std::max(1, (int) std::lround(NL * 0.2));
    int lo_ok = skip_lo, hi_ok = NL - 1 - skip_hi;
    if (hi_ok < lo_ok) {
        lo_ok = 1;
        hi_ok = NL - 1;
    }
    int width = std::max(1, std::min(hi_ok - lo_ok + 1, (int) std::lround(NL * 0.25)));
    int best_start = lo_ok;
    double best_sum = -1;
    for (int s = lo_ok; s + width - 1 <= hi_ok; s++) {
        double sum = 0;
        for (int L = s; L < s + width; L++) {
            sum += strength[(size_t) L];
        }
        if (sum > best_sum) {
            best_sum = sum;
            best_start = s;
        }
    }
    const int layer_start = best_start;
    const int layer_end = best_start + width - 1;

    // Scale: the file holds the raw difference divided by the number of
    // recommended layers, so strength 1 adds about one full difference in
    // total across those layers.
    // Layers outside the recommended range are saved as zeros: llama-server
    // takes one layer range for all its control vectors, so the app passes the
    // union of the dials' ranges, and each dial must still push only its own layers.
    const float per_layer = 1.0f / (float) width;
    for (int L = 0; L < NL; L++) {
        const float scale = (L >= layer_start && L <= layer_end) ? per_layer : 0.0f;
        for (auto & x : dirs[(size_t) L]) {
            x *= scale;
        }
    }
    // Calibrated on Qwen 3.5 2B with a cheerful versus gloomy dial (docs/brain-evidence):
    // 1 already shifts tone both ways, 1.5 is clear, 3 is heavy, 4 breaks the text.
    const float recommended = 1.5f;

    progress("Saving the dial");
    write_dial(out_path, b, dirs, layer_start, layer_end, recommended, (int) pos.size(), (int) neg.size());

    double secs = std::chrono::duration<double>(std::chrono::steady_clock::now() - t0).count();
    std::vector<std::string> notes;
    notes.push_back("A dial pushes the model's internal numbers in the direction that separates your two sets of "
                    "examples. It can also change things you did not intend, such as topic or length.");
    notes.push_back("It works only with the model it was built for.");
    if (cut > 0) {
        notes.push_back(std::to_string(cut) + " long example(s) were shortened to their first " +
                        std::to_string(MAX_DIAL_TEXT_TOKENS) + " pieces (tokens).");
    }
    if (pos.size() < 4 || neg.size() < 4) {
        notes.push_back("With only a few examples the dial may pick up their topic rather than their tone; more "
                        "examples (about 10 on each side) give a cleaner dial.");
    }

    std::string out = "{\"n_layers\":" + std::to_string(NL) + ",\"layer_strength\":[";
    for (int L = 0; L < NL; L++) {
        if (L) {
            out += ",";
        }
        json::put_num(out, strength[(size_t) L]);
    }
    out += "],\"layer_start\":" + std::to_string(layer_start);
    out += ",\"layer_end\":" + std::to_string(layer_end);
    out += ",\"recommended_strength\":";
    json::put_num(out, recommended);
    out += ",\"secs\":";
    json::put_num(out, secs);
    out += ",\"notes\":[";
    for (size_t i = 0; i < notes.size(); i++) {
        if (i) {
            out += ",";
        }
        json::put_str(out, notes[i]);
    }
    out += "]}";
    check_line("dial: layers %d..%d of %d, strongest relative difference %.3f", layer_start, layer_end, NL,
               *std::max_element(strength.begin(), strength.end()));
    progress("Dial built in %.1f seconds", secs);
    return out;
}

// ---------------------------------------------------------------------------

static void usage() {
    fprintf(stderr,
            "%s\n"
            "usage: lah-brain scan|steer < request.json > result.json\n"
            "       lah-brain --version\n"
            "env:   LAH_BRAIN_TIMEOUT_SECS (default %d), LAH_BRAIN_VERBOSE=1\n",
            LAH_BRAIN_VERSION, DEFAULT_TIMEOUT_SECS);
}

int main(int argc, char ** argv) {
#ifdef _WIN32
    // The request, the result and the messages are UTF-8 bytes: no text-mode
    // newline changes and no code page conversion on the way through.
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
    _setmode(_fileno(stderr), _O_BINARY);
#endif
    if (argc != 2) {
        usage();
        emit_error("usage: lah-brain scan|steer (request as JSON on stdin)");
        return 1;
    }
    std::string cmd = argv[1];
    if (cmd == "--version" || cmd == "-V") {
        printf("%s\n", LAH_BRAIN_VERSION);
        return 0;
    }
    if (cmd == "--help" || cmd == "-h") {
        usage();
        return 0;
    }
    if (cmd != "scan" && cmd != "steer") {
        usage();
        emit_error("unknown command \"" + cmd + "\" (use scan or steer)");
        return 1;
    }
    g_verbose = getenv("LAH_BRAIN_VERBOSE") != nullptr && strcmp(getenv("LAH_BRAIN_VERBOSE"), "0") != 0;

    int timeout = DEFAULT_TIMEOUT_SECS;
    if (const char * e = getenv("LAH_BRAIN_TIMEOUT_SECS")) {
        int v = atoi(e);
        if (v > 0) {
            timeout = v;
        }
    }
    std::thread([timeout]() {
        std::this_thread::sleep_for(std::chrono::seconds(timeout));
        emit_error("the brain tool took longer than " + std::to_string(timeout) + " seconds and stopped");
        fprintf(stderr, "error: timed out after %d seconds\n", timeout);
        fflush(stderr);
        std::_Exit(3);
    }).detach();

    std::string input;
    {
        char buf[65536];
        size_t got;
        while ((got = fread(buf, 1, sizeof buf, stdin)) > 0) {
            input.append(buf, got);
            if (input.size() > 16u * 1024 * 1024) {
                emit_error("the request is too large");
                return 1;
            }
        }
    }

    llama_log_set(log_cb, nullptr);
    ggml_log_set(log_cb, nullptr);
    try {
        json::Value req = json::Parser(input).parse();
        if (req.kind != json::Value::Kind::Object) {
            throw BadRequest("the request must be a JSON object");
        }
        llama_backend_init();
#if defined(_WIN32) || defined(__linux__)
        // The llama.cpp release builds for these systems keep each backend (the
        // CPU variants, Vulkan, CUDA) in its own library next to this program
        // and load them on request. (The macOS build links its backends.)
        ggml_backend_load_all();
#endif
        ggml_cpu_init();
        std::string result = cmd == "scan" ? cmd_scan(req) : cmd_steer(req);
        emit_result(result);
        llama_backend_free();
        return 0;
    } catch (const BadRequest & e) {
        fprintf(stderr, "error: %s\n", e.what());
        emit_error(e.what());
        return 1;
    } catch (const std::exception & e) {
        fprintf(stderr, "error: %s\n", e.what());
        emit_error(e.what());
        return 2;
    }
}
