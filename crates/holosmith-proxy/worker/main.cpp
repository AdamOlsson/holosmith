// holosmith-dictation-worker: one local whisper.cpp worker driven by holosmith-proxy over stdin/stdout.
//
// Exactly one backend compile macro must be defined by the image build:
// HOLOSMITH_DICTATION_BACKEND_CPU, HOLOSMITH_DICTATION_BACKEND_VULKAN or HOLOSMITH_DICTATION_BACKEND_ROCM.
// The worker validates its fixed argv/environment, loads the model once, reports the compiled backend as one JSON
// line, and then serves the line-JSON + raw-PCM protocol on stdin/stdout. It never writes audio or transcript text
// anywhere except the protocol reply on stdout; stderr is unused and diagnostics are discarded by the supervisor.
// CPU builds force whisper's use_gpu=false; Vulkan/ROCm builds require an initialized GPU backend/device and fail
// init with {"ok":false,"backend":"<backend>","error":"model-load-failed"} (exit 1) rather than falling back to CPU.

#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <iostream>
#include <string>
#include <vector>

#include <whisper.h>
#include <ggml-backend.h>

#if (defined(HOLOSMITH_DICTATION_BACKEND_CPU) + defined(HOLOSMITH_DICTATION_BACKEND_VULKAN) + \
     defined(HOLOSMITH_DICTATION_BACKEND_ROCM)) != 1
#error "define exactly one of HOLOSMITH_DICTATION_BACKEND_CPU, HOLOSMITH_DICTATION_BACKEND_VULKAN or HOLOSMITH_DICTATION_BACKEND_ROCM"
#endif

#if defined(HOLOSMITH_DICTATION_BACKEND_CPU)
static constexpr const char* kCompiledBackend = "cpu";
#elif defined(HOLOSMITH_DICTATION_BACKEND_VULKAN)
static constexpr const char* kCompiledBackend = "vulkan";
#elif defined(HOLOSMITH_DICTATION_BACKEND_ROCM)
static constexpr const char* kCompiledBackend = "rocm";
#endif

static constexpr int kThreads = 2;
static constexpr size_t kSampleRate = 16000;
static constexpr size_t kHardCutSeconds = 15;
static constexpr size_t kBytesPerSample = 2;
static constexpr size_t kMaxPcmBytes = kSampleRate * kHardCutSeconds * kBytesPerSample;
static constexpr size_t kMaxHeaderLine = 4096;

static void emit_line(const std::string& line) {
    std::cout << line << '\n';
    std::cout.flush();
}

static int fail_init(const char* error) {
    emit_line(std::string("{\"ok\":false,\"backend\":\"") + kCompiledBackend +
              "\",\"error\":\"" + error + "\"}");
    return 1;
}

static bool is_ascii_space(unsigned char c) {
    return c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == '\f' || c == '\v';
}

static std::string json_escape(const std::string& text) {
    static const char hex[] = "0123456789abcdef";
    std::string out;
    out.reserve(text.size() + 16);
    for (unsigned char c : text) {
        switch (c) {
            case '"':
                out += "\\\"";
                break;
            case '\\':
                out += "\\\\";
                break;
            case '\b':
                out += "\\b";
                break;
            case '\f':
                out += "\\f";
                break;
            case '\n':
                out += "\\n";
                break;
            case '\r':
                out += "\\r";
                break;
            case '\t':
                out += "\\t";
                break;
            default:
                if (c < 0x20) {
                    out += "\\u00";
                    out += hex[(c >> 4) & 0x0f];
                    out += hex[c & 0x0f];
                } else {
                    out += static_cast<char>(c);
                }
        }
    }
    return out;
}

static bool valid_language(const std::string& language) {
    if (language == "auto") {
        return true;
    }
    if (language.size() != 2) {
        return false;
    }
    for (unsigned char c : language) {
        if (c < 'a' || c > 'z') {
            return false;
        }
    }
    return true;
}

struct Args {
    std::string model;
    std::string language;
    bool have_model = false;
    bool have_language = false;
};

static bool parse_args(int argc, char** argv, Args& args) {
    for (int i = 1; i < argc; ++i) {
        const std::string flag = argv[i];
        if (flag == "--model") {
            if (args.have_model || i + 1 >= argc) {
                return false;
            }
            args.model = argv[++i];
            args.have_model = true;
        } else if (flag == "--language") {
            if (args.have_language || i + 1 >= argc) {
                return false;
            }
            args.language = argv[++i];
            args.have_language = true;
        } else {
            return false;
        }
    }
    return args.have_model && args.have_language && !args.model.empty() &&
           valid_language(args.language);
}

static bool parse_full_header(const std::string& line, size_t& bytes) {
    static const std::string prefix = "{\"op\":\"full\",\"bytes\":";
    if (line.size() <= prefix.size() + 1 || line.back() != '}') {
        return false;
    }
    if (line.compare(0, prefix.size(), prefix) != 0) {
        return false;
    }
    const size_t end = line.size() - 1;
    size_t value = 0;
    size_t digits = 0;
    for (size_t i = prefix.size(); i < end; ++i) {
        const unsigned char c = static_cast<unsigned char>(line[i]);
        if (c < '0' || c > '9') {
            return false;
        }
        if (digits == 0 && c == '0' && end - prefix.size() > 1) {
            return false;
        }
        if (digits >= 9) {
            return false;
        }
        value = value * 10 + static_cast<size_t>(c - '0');
        ++digits;
    }
    if (digits == 0 || value == 0 || value % 2 != 0 || value > kMaxPcmBytes) {
        return false;
    }
    bytes = value;
    return true;
}

// whisper.cpp silently falls back to its CPU backend when use_gpu is requested but the GPU backend has no
// usable device. GPU workers must fail closed instead: require the compiled backend to be registered with a
// GPU/IGPU device and prove that device initializes through the ggml backend API before loading the model.
// CPU workers never consult the GPU registry and force use_gpu=false.
#if defined(HOLOSMITH_DICTATION_BACKEND_VULKAN) || defined(HOLOSMITH_DICTATION_BACKEND_ROCM)
static bool gpu_backend_usable() {
#if defined(HOLOSMITH_DICTATION_BACKEND_VULKAN)
    // ggml-vulkan.h: GGML_VK_NAME
    static constexpr const char* kGpuBackendRegName = "Vulkan";
#else
    // ggml-cuda.h with GGML_USE_HIP: GGML_CUDA_NAME
    static constexpr const char* kGpuBackendRegName = "ROCm";
#endif
    try {
        const size_t device_count = ggml_backend_dev_count();
        for (size_t i = 0; i < device_count; ++i) {
            ggml_backend_dev_t device = ggml_backend_dev_get(i);
            if (device == nullptr) {
                continue;
            }
            const enum ggml_backend_dev_type type = ggml_backend_dev_type(device);
            if (type != GGML_BACKEND_DEVICE_TYPE_GPU && type != GGML_BACKEND_DEVICE_TYPE_IGPU) {
                continue;
            }
            ggml_backend_reg_t reg = ggml_backend_dev_backend_reg(device);
            const char* reg_name = reg != nullptr ? ggml_backend_reg_name(reg) : nullptr;
            if (reg_name == nullptr || std::strcmp(reg_name, kGpuBackendRegName) != 0) {
                continue;
            }
            ggml_backend_t initialized = ggml_backend_dev_init(device, nullptr);
            if (initialized == nullptr) {
                continue;
            }
            ggml_backend_free(initialized);
            return true;
        }
    } catch (...) {
        return false;
    }
    return false;
}
#endif

static bool transcribe(whisper_context* ctx, const std::vector<uint8_t>& pcm,
                       const std::string& language, std::string& text) {
    const size_t sample_count = pcm.size() / kBytesPerSample;
    std::vector<float> samples(sample_count);
    for (size_t i = 0; i < sample_count; ++i) {
        const uint32_t raw = static_cast<uint32_t>(pcm[2 * i]) |
                             (static_cast<uint32_t>(pcm[2 * i + 1]) << 8);
        int32_t value = static_cast<int32_t>(raw);
        if (value >= 32768) {
            value -= 65536;
        }
        samples[i] = static_cast<float>(value) / 32768.0f;
    }
    whisper_full_params params = whisper_full_default_params(WHISPER_SAMPLING_GREEDY);
    params.n_threads = kThreads;
    params.language = (language == "auto") ? nullptr : language.c_str();
    params.translate = false;
    params.no_context = true;
    params.print_progress = false;
    params.print_realtime = false;
    params.print_timestamps = false;
    params.print_special = false;
    if (whisper_full(ctx, params, samples.data(), static_cast<int>(samples.size())) != 0) {
        return false;
    }
    std::string raw_text;
    const int segments = whisper_full_n_segments(ctx);
    for (int i = 0; i < segments; ++i) {
        const char* segment = whisper_full_get_segment_text(ctx, i);
        if (segment != nullptr) {
            raw_text += segment;
        }
    }
    size_t begin = 0;
    while (begin < raw_text.size() && is_ascii_space(static_cast<unsigned char>(raw_text[begin]))) {
        ++begin;
    }
    size_t end = raw_text.size();
    while (end > begin && is_ascii_space(static_cast<unsigned char>(raw_text[end - 1]))) {
        --end;
    }
    text.assign(raw_text, begin, end - begin);
    return true;
}

struct ContextGuard {
    whisper_context* ctx;
    ~ContextGuard() {
        if (ctx != nullptr) {
            whisper_free(ctx);
        }
    }
};

int main(int argc, char** argv) {
    std::ios::sync_with_stdio(false);
    std::cin.tie(nullptr);

    Args args;
    if (!parse_args(argc, argv, args)) {
        return fail_init("invalid-config");
    }
    const char* threads_env = std::getenv("HOLOSMITH_DICTATION_THREADS");
    if (threads_env != nullptr && std::string(threads_env) != std::to_string(kThreads)) {
        return fail_init("invalid-config");
    }
    const char* backend_env = std::getenv("HOLOSMITH_DICTATION_BACKEND");
    if (backend_env != nullptr && std::strcmp(backend_env, kCompiledBackend) != 0) {
        return fail_init("backend-mismatch");
    }

    whisper_context_params context_params = whisper_context_default_params();
#if defined(HOLOSMITH_DICTATION_BACKEND_CPU)
    context_params.use_gpu = false;
#else
    if (!gpu_backend_usable()) {
        // Fail closed before loading the model on CPU; the supervisor reports available:false and never
        // respawns. A GPU smoke runs the built worker without a usable GPU device and expects this
        // structured error line and a nonzero exit, never {"ok":true,...}.
        return fail_init("model-load-failed");
    }
    context_params.use_gpu = true;
#endif
    context_params.gpu_device = 0;
    whisper_context* raw_context =
        whisper_init_from_file_with_params(args.model.c_str(), context_params);
    if (raw_context == nullptr) {
        return fail_init("model-load-failed");
    }
    ContextGuard context{raw_context};
    emit_line(std::string("{\"ok\":true,\"backend\":\"") + kCompiledBackend + "\"}");

    std::string line;
    while (std::getline(std::cin, line)) {
        if (!line.empty() && line.back() == '\r') {
            line.pop_back();
        }
        if (line.size() > kMaxHeaderLine) {
            emit_line("{\"ok\":false,\"error\":\"bad-request\"}");
            continue;
        }
        if (line == "{\"op\":\"shutdown\"}") {
            emit_line("{\"ok\":true}");
            return 0;
        }
        size_t bytes = 0;
        if (!parse_full_header(line, bytes)) {
            emit_line("{\"ok\":false,\"error\":\"bad-request\"}");
            continue;
        }
        std::vector<uint8_t> pcm(bytes);
        std::cin.read(reinterpret_cast<char*>(pcm.data()),
                      static_cast<std::streamsize>(pcm.size()));
        if (static_cast<size_t>(std::cin.gcount()) != bytes) {
            emit_line("{\"ok\":false,\"error\":\"bad-request\"}");
            return 1;
        }
        std::string text;
        if (!transcribe(context.ctx, pcm, args.language, text)) {
            emit_line("{\"ok\":false,\"error\":\"inference-failed\"}");
            continue;
        }
        emit_line(std::string("{\"ok\":true,\"text\":\"") + json_escape(text) + "\"}");
    }
    return 0;
}
