// The C side of the PNG decoder comparison: libpng, libspng and Wuffs, measured as eval/png-decoders' Rust harness
// (src/main.rs) measures the app's fork.
//
//   png-c-harness time [--secs S] FILE...     median ms per decode, one thread, full size; counting off
//   png-c-harness allocs FILE...              one decode's heap calls after two warm-ups; counting on
//   png-c-harness dump DIR FILE...            each decoder's output as DIR/NAME.DECODER.raw and .txt (a `status=` line,
//                                             as the Rust harness's `dump` writes them), read by `compare-dumps`
//   png-c-harness profile --decoder NAME [--secs S] FILE...   one decoder decoding for S seconds, for a profiler
//   png-c-harness inflate [--secs S] DIR NAME...       zlib's inflate alone on DIR/NAME.zlib (the Rust dump's stream)
//   png-c-harness inflate-stream [--secs S] DIR NAME...  zlib streamed in the manifest's pieces (DIR/NAME.stream.txt)
//   png-c-harness inflate-wuffs [--secs S] DIR NAME...   Wuffs' zlib decoder, streamed and in one call
//
// The Rust harness's `dump` writes the streams and their manifests; the C inflate commands read them, so both inflaters
// get the same bytes and the same piece and window sizes. The time command runs with the counting hooks inert (heap::enable
// is off). Only allocs turns them on. Each decoder is created once per command and used for every file, as the Rust
// harness's Decoders is.
#include <algorithm>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <map>
#include <memory>
#include <string>
#include <vector>

#include <zlib.h>

#include "alloc_count.h"
#include "decoder.h"
#include "png_info.h"

namespace {

volatile size_t sink = 0;  // the decoders' output sizes are read here, so no decode is optimised away

double now_ms() {
    using clock = std::chrono::steady_clock;
    return std::chrono::duration<double, std::milli>(clock::now().time_since_epoch()).count();
}

bool read_file(const std::string& path, std::vector<uint8_t>& bytes) {
    std::ifstream f(path, std::ios::binary | std::ios::ate);
    if (!f) return false;
    const std::streamoff size = f.tellg();  // -1 when the size cannot be found
    if (size < 0) return false;
    bytes.resize(size_t(size));
    f.seekg(0);
    return bool(f.read(reinterpret_cast<char*>(bytes.data()), size));
}

std::string stem(const std::string& path) {
    size_t slash = path.find_last_of("/\\");
    std::string name = slash == std::string::npos ? path : path.substr(slash + 1);
    size_t dot = name.find_last_of('.');
    return dot == std::string::npos ? name : name.substr(0, dot);
}

// A decoder with the name it is reported and dumped under (its DecoderSpec's name).
struct Entry {
    std::string name;
    std::unique_ptr<Decoder> dec;
};

std::vector<Entry> make_all() {
    std::vector<DecoderSpec> specs;
    add_libpng(specs);
    add_libspng(specs);
    add_wuffs(specs);
    std::vector<Entry> entries;
    for (const auto& spec : specs) entries.push_back({spec.name, spec.make()});
    return entries;
}

// The median over time's protocol: two warm-ups, at least five samples and `budget` seconds in all. `f` returns false on
// a failure, and the median is then -1.
template <typename F>
double median_ms(double budget, F f) {
    for (int w = 0; w < 2; w++) {
        if (!f()) return -1;
    }
    std::vector<double> samples;
    const double start = now_ms();
    while (samples.size() < 5 || now_ms() - start < budget * 1e3) {
        const double t = now_ms();
        if (!f()) return -1;
        samples.push_back(now_ms() - t);
    }
    std::sort(samples.begin(), samples.end());
    return samples[samples.size() / 2];
}

// The row label as the Rust harness writes it: megapixels, channels and bits.
std::string label(const PngInfo& info) {
    char buf[64];
    std::snprintf(buf, sizeof buf, "%5.2f MP  %u ch  %2u-bit", double(info.width) * info.height / 1e6, info.channels(),
                  info.bytes_per_sample() * 8);
    return buf;
}

// The file's bytes and header; false (with a message) when it is not a PNG.
bool load(const std::string& path, std::vector<uint8_t>& bytes, PngInfo& info) {
    std::string err;
    if (!read_file(path, bytes)) {
        std::fprintf(stderr, "%s: cannot read\n", path.c_str());
        return false;
    }
    if (!parse_png_info(bytes, info, err)) {
        std::fprintf(stderr, "%s: %s\n", path.c_str(), err.c_str());
        return false;
    }
    return true;
}

int time_mode(const std::vector<std::string>& args) {
    double budget = 1.0;
    size_t first = 0;
    if (args.size() >= 2 && args[0] == "--secs") {
        budget = std::atof(args[1].c_str());
        first = 2;
    }
    auto decoders = make_all();
    size_t width = 0;
    for (size_t i = first; i < args.size(); i++) width = std::max(width, stem(args[i]).size());
    std::printf("%*s  %26s", int(width), "", "");
    for (const auto& e : decoders) std::printf(" %15s", e.name.c_str());
    std::printf("   (median ms per decode)\n");
    for (size_t i = first; i < args.size(); i++) {
        std::vector<uint8_t> bytes;
        PngInfo info;
        if (!load(args[i], bytes, info)) return 1;
        std::printf("%-*s  %s", int(width), stem(args[i]).c_str(), label(info).c_str());
        for (auto& e : decoders) {
            Decoder& dec = *e.dec;
            Result r = dec.decode(bytes, info);
            if (r.status == Status::Unsupported) {
                std::printf(" %15s", "n/c");
                continue;
            }
            if (r.status == Status::Failed) {
                std::printf(" %15s", "failed");
                continue;
            }
            const double ms = median_ms(budget, [&] {
                Result again = dec.decode(bytes, info);
                sink = sink + again.why.size() + dec.out().size();
                return again.status == Status::Ok;
            });
            if (ms < 0) {
                std::printf(" %15s", "failed");
                continue;
            }
            std::printf(" %15.2f", ms);
        }
        std::printf("\n");
        std::fflush(stdout);
    }
    return 0;
}

int allocs_mode(const std::vector<std::string>& args) {
    auto decoders = make_all();
    std::printf("Heap calls per decode, steady state (after two warm-ups): calls, KiB requested, peak KiB above the "
                "live bytes at the start.\n");
    size_t width = 0;
    for (const auto& a : args) width = std::max(width, stem(a).size());
    for (const auto& path : args) {
        std::vector<uint8_t> bytes;
        PngInfo info;
        if (!load(path, bytes, info)) return 1;
        std::printf("%-*s", int(width), stem(path).c_str());
        for (auto& e : decoders) {
            Decoder& dec = *e.dec;
            const std::string who = e.name;
            Result r = dec.decode(bytes, info);
            if (r.status != Status::Ok) {
                std::printf("  %s: %s", who.c_str(), r.status == Status::Failed ? "failed" : "not comparable");
                continue;
            }
            for (int w = 0; w < 2; w++) sink = sink + dec.decode(bytes, info).why.size();
            heap::reset();
            const int64_t start = heap::totals().live;
            Result measured = dec.decode(bytes, info);
            const heap::Totals t = heap::totals();
            sink = sink + measured.why.size();
            std::printf("  %s: %llu calls, %.0f KiB, peak %.0f KiB", who.c_str(), static_cast<unsigned long long>(t.calls),
                        double(t.requested) / 1024.0, double(t.peak - start) / 1024.0);
        }
        std::printf("\n");
        std::fflush(stdout);
    }
    return 0;
}

// The stream and its manifest, as the Rust dump wrote them: DIR/NAME.zlib (the IDAT stream joined) and DIR/NAME.stream.txt,
// one line of key=value fields: scanline_bytes, interlace, chunk, window and history. False, with `err` set, when either
// file is missing or the manifest lacks a field.
struct Stream {
    std::vector<uint8_t> zlib;
    StreamSpec spec;
};

bool read_stream(const std::string& dir, const std::string& name, Stream& s, std::string& err) {
    if (!read_file(dir + "/" + name + ".zlib", s.zlib)) {
        err = "no " + name + ".zlib in " + dir;
        return false;
    }
    std::vector<uint8_t> text;
    if (!read_file(dir + "/" + name + ".stream.txt", text)) {
        err = "no " + name + ".stream.txt in " + dir;
        return false;
    }
    std::map<std::string, unsigned long long> fields;
    const std::string line(text.begin(), text.end());
    size_t at = 0;
    while (at < line.size()) {
        const size_t end = std::min(line.find_first_of(" \n", at), line.size());
        const std::string token = line.substr(at, end - at);
        const size_t eq = token.find('=');
        if (eq != std::string::npos) fields[token.substr(0, eq)] = std::strtoull(token.c_str() + eq + 1, nullptr, 10);
        at = end + 1;
    }
    for (const char* key : {"scanline_bytes", "interlace", "chunk", "window", "history"}) {
        if (!fields.count(key)) {
            err = std::string("the manifest of ") + name + " has no " + key;
            return false;
        }
    }
    s.spec.scanline_bytes = size_t(fields["scanline_bytes"]);
    s.spec.interlace = fields["interlace"] != 0;
    s.spec.chunk = size_t(fields["chunk"]);
    s.spec.window = size_t(fields["window"]);
    s.spec.history = size_t(fields["history"]);
    return true;
}

// One inflate of `stream` into `out` (exactly the stored size) with `s`, which is initialised or reset.
bool inflate_once(z_stream& s, const std::vector<uint8_t>& stream, std::vector<uint8_t>& out) {
    s.next_in = const_cast<Bytef*>(stream.data());
    s.avail_in = uInt(stream.size());
    s.next_out = out.data();
    s.avail_out = uInt(out.size());
    return inflate(&s, Z_FINISH) == Z_STREAM_END && s.total_out == out.size();
}

// PNG_INFLATE_NO_CHECKSUM=1 times the inflate the way the app's fork runs it: no zlib checksum (the fork ignores it, as
// png does by default). zlib then reads raw deflate, which starts after the stream's 2-byte zlib header.
bool no_checksum() { return std::getenv("PNG_INFLATE_NO_CHECKSUM") != nullptr; }
int init_inflate(z_stream* s) { return no_checksum() ? inflateInit2(s, -15) : inflateInit(s); }
// The input the inflate takes: the whole zlib stream, or with no checksum its raw deflate (from the 2-byte header on). False
// when the stream is shorter than that header, which is no zlib stream at all.
bool zlib_input(const std::vector<uint8_t>& whole, std::vector<uint8_t>& input) {
    if (whole.size() < 2) return false;
    input = no_checksum() ? std::vector<uint8_t>(whole.begin() + 2, whole.end()) : whole;
    return true;
}

// The stream inflated the way a streaming reader does it, as Rust's inflate_stream does for fdeflate: input in the
// manifest's `chunk` pieces, output into the `window` (zlib keeps its own history, so the window is reused and needs no
// rolling). False if the stream doesn't end or doesn't inflate to the manifest's scanline bytes.
bool inflate_streamed(z_stream& s, const std::vector<uint8_t>& stream, std::vector<uint8_t>& window, const StreamSpec& spec) {
    const size_t raw = spec.scanline_bytes;
    size_t at = 0;
    while (true) {
        const size_t end = std::min(at + spec.chunk, stream.size());
        s.next_in = const_cast<Bytef*>(stream.data() + at);
        s.avail_in = uInt(end - at);
        int rc = Z_OK;
        do {
            s.next_out = window.data();
            s.avail_out = uInt(window.size());
            rc = inflate(&s, Z_NO_FLUSH);
            if (rc != Z_OK && rc != Z_STREAM_END && rc != Z_BUF_ERROR) return false;
        } while (rc == Z_OK && s.avail_out == 0);
        if (rc == Z_STREAM_END) return s.total_out == raw;
        at = end;
        if (at == stream.size()) return false;  // the stream ended without Z_STREAM_END
    }
}

// The names of the inflate commands' arguments: [--secs S] DIR NAME...
struct InflateArgs {
    double budget = 1.0;
    std::string dir;
    std::vector<std::string> names;
};

bool parse_inflate_args(const std::vector<std::string>& args, InflateArgs& out) {
    size_t first = 0;
    if (args.size() >= 2 && args[0] == "--secs") {
        out.budget = std::atof(args[1].c_str());
        first = 2;
    }
    if (args.size() < first + 2) return false;
    out.dir = args[first];
    out.names.assign(args.begin() + first + 1, args.end());
    return true;
}

// The inflate step alone, with zlib (what libpng and libspng inflate with), on each file's stream into its scanlines:
// once with one inflate state reset between decodes, once with a new state each decode (libpng's way). Interlaced files
// are skipped; a file whose stream cannot be read is skipped with its reason. The Rust harness's `inflate` times fdeflate
// the same way.
int inflate_mode(const std::vector<std::string>& args) {
    InflateArgs a;
    if (!parse_inflate_args(args, a)) {
        std::fprintf(stderr, "usage: png-c-harness inflate [--secs S] DIR NAME...\n");
        return 2;
    }
    size_t width = 0;
    for (const auto& n : a.names) width = std::max(width, n.size());
    std::printf("Inflate only (zlib), median ms per decode: the IDAT stream to its scanlines.\n");
    std::printf("%*s  %22s  %22s\n", int(width), "", "reset, reused", "new per decode");
    for (const auto& name : a.names) {
        Stream s;
        std::string err;
        if (!read_stream(a.dir, name, s, err)) {
            std::printf("%-*s  skipped: %s\n", int(width), name.c_str(), err.c_str());
            continue;
        }
        if (s.spec.interlace) {
            std::printf("%-*s  interlaced: skipped\n", int(width), name.c_str());
            continue;
        }
        std::vector<uint8_t> stream;
        if (!zlib_input(s.zlib, stream)) {
            std::printf("%-*s  skipped: the stream is under two bytes\n", int(width), name.c_str());
            continue;
        }
        std::vector<uint8_t> out(s.spec.scanline_bytes);
        z_stream z{};
        if (init_inflate(&z) != Z_OK) return 1;
        const double reused = median_ms(a.budget, [&] { return inflateReset(&z) == Z_OK && inflate_once(z, stream, out); });
        inflateEnd(&z);
        const double fresh = median_ms(a.budget, [&] {
            z_stream t{};
            if (init_inflate(&t) != Z_OK) return false;
            const bool ok = inflate_once(t, stream, out);
            inflateEnd(&t);
            return ok;
        });
        if (reused < 0 || fresh < 0) {
            std::fprintf(stderr, "%s: inflate failed\n", name.c_str());
            return 1;
        }
        std::printf("%-*s  %22.2f  %22.2f\n", int(width), name.c_str(), reused, fresh);
        std::fflush(stdout);
    }
    return 0;
}

// inflate_streamed on each file's IDAT stream with zlib: one inflate state reset between decodes, and a new state each
// decode (libpng's way). Interlaced files are skipped, as in inflate_mode.
int inflate_stream_mode(const std::vector<std::string>& args) {
    InflateArgs a;
    if (!parse_inflate_args(args, a)) {
        std::fprintf(stderr, "usage: png-c-harness inflate-stream [--secs S] DIR NAME...\n");
        return 2;
    }
    size_t width = 0;
    for (const auto& n : a.names) width = std::max(width, n.size());
    std::printf("Inflate, streamed (zlib, input in pieces of the manifest's chunk, output in its window), median ms per decode.\n");
    std::printf("%*s  %22s  %22s\n", int(width), "", "reset, reused", "new per decode");
    for (const auto& name : a.names) {
        Stream s;
        std::string err;
        if (!read_stream(a.dir, name, s, err)) {
            std::printf("%-*s  skipped: %s\n", int(width), name.c_str(), err.c_str());
            continue;
        }
        if (s.spec.interlace) {
            std::printf("%-*s  interlaced: skipped\n", int(width), name.c_str());
            continue;
        }
        std::vector<uint8_t> stream;
        if (!zlib_input(s.zlib, stream)) {
            std::printf("%-*s  skipped: the stream is under two bytes\n", int(width), name.c_str());
            continue;
        }
        std::vector<uint8_t> window(s.spec.window);
        z_stream z{};
        if (init_inflate(&z) != Z_OK) return 1;
        const double reused = median_ms(a.budget, [&] { return inflateReset(&z) == Z_OK && inflate_streamed(z, stream, window, s.spec); });
        inflateEnd(&z);
        const double fresh = median_ms(a.budget, [&] {
            z_stream t{};
            if (init_inflate(&t) != Z_OK) return false;
            const bool ok = inflate_streamed(t, stream, window, s.spec);
            inflateEnd(&t);
            return ok;
        });
        if (reused < 0 || fresh < 0) {
            std::fprintf(stderr, "%s: streamed inflate failed\n", name.c_str());
            return 1;
        }
        std::printf("%-*s  %22.2f  %22.2f\n", int(width), name.c_str(), reused, fresh);
        std::fflush(stdout);
    }
    return 0;
}

// wuffs_inflate_stream (Wuffs' zlib decoder, streamed) on each file's IDAT stream: one decoder reset between decodes, and
// a new decoder each decode. Interlaced files are skipped, as in inflate_stream_mode.
int inflate_wuffs_mode(const std::vector<std::string>& args) {
    InflateArgs a;
    if (!parse_inflate_args(args, a)) {
        std::fprintf(stderr, "usage: png-c-harness inflate-wuffs [--secs S] DIR NAME...\n");
        return 2;
    }
    size_t width = 0;
    for (const auto& n : a.names) width = std::max(width, n.size());
    std::printf("Inflate, Wuffs zlib, median ms per decode: streamed (input in pieces of the manifest's chunk, output in its window) and in one call.\n");
    std::printf("%*s  %22s  %22s  %22s  %22s\n", int(width), "", "streamed, reused", "streamed, new", "one call, reused", "one call, new");
    for (const auto& name : a.names) {
        Stream s;
        std::string err;
        if (!read_stream(a.dir, name, s, err)) {
            std::printf("%-*s  skipped: %s\n", int(width), name.c_str(), err.c_str());
            continue;
        }
        if (s.spec.interlace) {
            std::printf("%-*s  interlaced: skipped\n", int(width), name.c_str());
            continue;
        }
        const std::vector<uint8_t>& stream = s.zlib;
        const size_t raw = s.spec.scanline_bytes;
        std::vector<uint8_t> window(s.spec.window);
        const double budget = a.budget;
        const double reused = median_ms(budget, [&] { return wuffs_inflate_stream(stream, window, s.spec, false); });
        const double fresh = median_ms(budget, [&] { return wuffs_inflate_stream(stream, window, s.spec, true); });
        std::vector<uint8_t> whole(raw);
        const double once_reused = median_ms(budget, [&] { return wuffs_inflate_once(stream, whole, false); });
        const double once_fresh = median_ms(budget, [&] { return wuffs_inflate_once(stream, whole, true); });
        if (reused < 0 || fresh < 0 || once_reused < 0 || once_fresh < 0) {
            std::fprintf(stderr, "%s: Wuffs inflate failed\n", name.c_str());
            return 1;
        }
        std::printf("%-*s  %22.2f  %22.2f  %22.2f  %22.2f\n", int(width), name.c_str(), reused, fresh, once_reused, once_fresh);
        std::fflush(stdout);
    }
    return 0;
}

// Each decoder's output for each file, as DIR/NAME.DECODER.raw and DIR/NAME.DECODER.txt: the samples, and one `status=` line
// (`status=ok width= height= channels= bytes_per_sample=`, or `status=failed why=` / `status=unsupported why=`), the format
// the Rust harness's `dump` writes and `compare-dumps` reads.
int dump_mode(const std::vector<std::string>& args) {
    if (args.size() < 2) {
        std::fprintf(stderr, "usage: png-c-harness dump DIR FILE...\n");
        return 2;
    }
    const std::string dir = args[0];
    auto decoders = make_all();
    for (size_t i = 1; i < args.size(); i++) {
        std::vector<uint8_t> bytes;
        PngInfo info;
        if (!load(args[i], bytes, info)) return 1;
        for (auto& e : decoders) {
            const Result r = e.dec->decode(bytes, info);
            const std::string base = dir + "/" + stem(args[i]) + "." + e.name;
            std::string line;
            if (r.status == Status::Ok) {
                const Dims& d = e.dec->dims();
                line = "status=ok width=" + std::to_string(d.width) + " height=" + std::to_string(d.height) +
                       " channels=" + std::to_string(d.channels) + " bytes_per_sample=" + std::to_string(d.bytes_per_sample) + "\n";
                std::FILE* f = std::fopen((base + ".raw").c_str(), "wb");
                if (!f) return 1;
                std::fwrite(e.dec->out().data(), 1, e.dec->out().size(), f);
                std::fclose(f);
            } else {
                const char* status = r.status == Status::Failed ? "failed" : "unsupported";
                line = std::string("status=") + status + " why=" + r.why + "\n";
            }
            std::FILE* t = std::fopen((base + ".txt").c_str(), "wb");
            if (!t) return 1;
            std::fwrite(line.data(), 1, line.size(), t);
            std::fclose(t);
            std::printf("%s\n", (base + ".txt").c_str());
        }
    }
    return 0;
}

}  // namespace

// profile --decoder NAME [--secs S] FILE...: one decoder (libpng, libspng or wuffs) decoding each file in turn for S
// seconds, for a profiler to sample. It prints the decode count, not a time: the timings come from `time`.
int profile_mode(const std::vector<std::string>& args) {
    std::string want;
    double budget = 1.0;
    size_t first = 0;
    while (first + 1 < args.size() && args[first].rfind("--", 0) == 0) {
        if (args[first] == "--decoder") want = args[first + 1];
        else if (args[first] == "--secs") budget = std::atof(args[first + 1].c_str());
        else break;
        first += 2;
    }
    auto decoders = make_all();
    size_t index = decoders.size();
    for (size_t i = 0; i < decoders.size(); i++) {
        if (decoders[i].name == want) index = i;
    }
    if (index == decoders.size()) {
        std::fprintf(stderr, "usage: png-c-harness profile --decoder {libpng|libspng|wuffs} [--secs S] FILE...\n");
        return 2;
    }
    for (size_t i = first; i < args.size(); i++) {
        std::vector<uint8_t> bytes;
        PngInfo info;
        if (!load(args[i], bytes, info)) return 1;
        Decoder& dec = *decoders[index].dec;
        const double start = now_ms();
        size_t decodes = 0;
        while (now_ms() - start < budget * 1e3) {
            Result r = dec.decode(bytes, info);
            if (r.status != Status::Ok) {
                std::fprintf(stderr, "%s: %s\n", stem(args[i]).c_str(), r.why.c_str());
                return 1;
            }
            sink = sink + dec.out().size();
            decodes++;
        }
        std::printf("%s: %zu decodes of %s in %.1f s\n", stem(args[i]).c_str(), decodes, want.c_str(), budget);
    }
    return 0;
}

int main(int argc, char** argv) {
    std::vector<std::string> args(argv + 1, argv + argc);
    if (args.empty()) {
        std::fprintf(stderr,
                     "usage: png-c-harness time [--secs S] FILE... | allocs FILE... | dump DIR FILE... | "
                     "profile --decoder NAME [--secs S] FILE... | inflate [--secs S] DIR NAME... | inflate-stream [--secs S] DIR NAME... | "
                     "inflate-wuffs [--secs S] DIR NAME...\n");
        return 2;
    }
    const std::string cmd = args[0];
    args.erase(args.begin());
    heap::enable(cmd == "allocs");  // before any decode: only the allocs command counts
    if (cmd == "time") return time_mode(args);
    if (cmd == "allocs") return allocs_mode(args);
    if (cmd == "dump") return dump_mode(args);
    if (cmd == "inflate") return inflate_mode(args);
    if (cmd == "inflate-stream") return inflate_stream_mode(args);
    if (cmd == "inflate-wuffs") return inflate_wuffs_mode(args);
    if (cmd == "profile") return profile_mode(args);
    std::fprintf(stderr, "unknown command %s\n", cmd.c_str());
    return 2;
}
