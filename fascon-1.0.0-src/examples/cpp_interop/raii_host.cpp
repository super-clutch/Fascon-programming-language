// raii_host.cpp — raii.fsc の C++ の形（build/raii.fascon.cpp）を #include する 1 つの C++ のファイル。生成された関数は
// ここでは static inline なので、下の RAII の包みはそれをそのまま（ゼロオーバーヘッドで）呼ぶ
// raii_host.cpp — the one C++ file that #includes the C++ form of raii.fsc (build/raii.fascon.cpp). The generated
// functions are static inline here, so the RAII wrappers below call them directly (zero overhead)
#include <cstdint>
#include <cstdio>

#include "raii.fascon.cpp"

namespace {

// Fascon の表 @jobs の 1 スロット。コンストラクタで確保し、デストラクタで解放する（コピーはできない）
// one slot of the Fascon table @jobs: allocated by the constructor, freed by the destructor (not copyable)
class JobSlot {
public:
    explicit JobSlot(const fsc_Job &v) noexcept : id_(arena_jobs_alloc(&v)) {}
    ~JobSlot() {
        if (id_ != 0u) {
            (void)arena_jobs_free(id_);
        }
    }
    JobSlot(const JobSlot &) = delete;
    JobSlot &operator=(const JobSlot &) = delete;
    explicit operator bool() const noexcept { return id_ != 0u; }
    // 世代の検査つきの読み書き（解放した後の古い Id なら nullptr） / generation-checked access (nullptr for a stale Id)
    fsc_Job *get() const noexcept { return arena_jobs_get(id_); }

private:
    fsc_Id_jobs id_;
};

// seq blink を完了まで進める（状態は C++ のメンバー） / drives seq blink to completion (the state is a C++ member)
class BlinkRun {
public:
    std::uint32_t run() noexcept {
        std::uint32_t calls = 1;
        while (!fsc_blink(&state_, &count_)) {
            calls++;
        }
        return calls;
    }

private:
    std::uint16_t state_ = 0;
    std::uint32_t count_ = 0;
};

}  // namespace

extern "C" int64_t cpp_raii_demo(void) {
    int64_t total = 0;
    {
        JobSlot a(fsc_Job{ .id = 1u, .done_steps = 0u });
        JobSlot b(fsc_Job{ .id = 2u, .done_steps = 0u });
        JobSlot c(fsc_Job{ .id = 3u, .done_steps = 0u });
        JobSlot d(fsc_Job{ .id = 4u, .done_steps = 0u });
        JobSlot e(fsc_Job{ .id = 5u, .done_steps = 0u });  // 4 スロットしかない / there are only 4 slots
        std::printf("[C++] 4 slots taken, a fifth one: %s\n", e ? "taken (unexpected)" : "refused");
        a.get()->done_steps = BlinkRun().run();
        total = static_cast<int64_t>(a.get()->done_steps) * 100 + b.get()->id + c.get()->id + d.get()->id;
    }  // デストラクタが 4 つのスロットを返す / the destructors give the 4 slots back
    JobSlot again(fsc_Job{ .id = 9u, .done_steps = 0u });
    std::printf("[C++] after the scope a slot is free again: %s\n", again ? "yes" : "no");
    std::fflush(stdout);
    return total;
}
