// counter_bridge.cpp — tools/cpp_bridge.py (Fascon 1.0.0) が counter.bridge.json から作った C++ 側のグルー。手で直さない
// counter_bridge.cpp — the C++ glue made by tools/cpp_bridge.py (Fascon 1.0.0) from counter.bridge.json; do not edit
//
// 境界の決まり / the rules of the boundary:
//   - C++ のオブジェクトは下の固定長のスロット表に配置 new で置く（new / malloc なし）。Fascon は Id<@cpp_<Class>> だけを持つ
//     C++ objects live in the fixed slot tables below, built with placement new (no new / malloc); Fascon holds
//     Id<@cpp_<Class>> only
//   - Fascon の世代の検査が古い Id を止める（0x000D）。ここに届いたスロットも確かめ、無効なら同じ 0x000D で止める
//     the Fascon generation check stops stale Ids (0x000D); slots arriving here are checked again and stop with the
//     same 0x000D when invalid
//   - 例外は境界の外へ出さない: noexcept でない関数は try / catch で捕まえ、FaultError の番号（errno と同じ値）を返す
//     exceptions never leave the boundary: functions that are not noexcept catch them and return a FaultError code
//     (the errno values)
//   - ビュー（f20_slice_t * と T *）は呼び出しの間だけ使い、ポインタをどこにも残さない
//     views (f20_slice_t * and T *) are used for the call only and the pointers are never kept
//
// 翻訳 / build: c++ -std=c++20 -c counter_bridge.cpp -I<the folder of fascon2_rt.h> -I<the folder of the headers>

#include "counter.hpp"

#include <cstddef>
#include <cstdint>
#include <exception>
#include <memory>
#include <new>
#include <span>
#include <stdexcept>
#include <type_traits>

#include "fascon2_rt.h"  // f20_slice_t・fascon_plat_kernel_panic・FASCON_PANIC_STALE_ID（C のリンケージ / C linkage）

// 幅が処理系で変わる型の確認（data/cpp_bridge_types.json の size） / checks for types whose width depends on the
// platform (size in data/cpp_bridge_types.json)
static_assert(sizeof(std::size_t) == 8, "cpp_bridge: std::size_t must be 8 bytes (data/cpp_bridge_types.json)");
static_assert(sizeof(int) == 4, "cpp_bridge: int must be 4 bytes (data/cpp_bridge_types.json)");

// POD demo::geo::Vec3 ↔ Fascon #[stable_abi] struct demo_geo_Vec3: Fascon の生成 C と同じ並びの写し / a copy with the layout of the
// struct in the generated C
struct demo_geo_Vec3_fascon {
    double x;
    double y;
    double z;
};
static_assert(std::is_standard_layout_v<demo::geo::Vec3> && std::is_trivially_copyable_v<demo::geo::Vec3>, "cpp_bridge: demo::geo::Vec3 must be a POD struct");
static_assert(sizeof(demo::geo::Vec3) == sizeof(demo_geo_Vec3_fascon) && alignof(demo::geo::Vec3) == alignof(demo_geo_Vec3_fascon), "cpp_bridge: the size of demo::geo::Vec3 differs from #[stable_abi] demo_geo_Vec3");
static_assert(offsetof(demo::geo::Vec3, x) == offsetof(demo_geo_Vec3_fascon, x), "cpp_bridge: demo::geo::Vec3::x is not where #[stable_abi] demo_geo_Vec3 has it");
static_assert(offsetof(demo::geo::Vec3, y) == offsetof(demo_geo_Vec3_fascon, y), "cpp_bridge: demo::geo::Vec3::y is not where #[stable_abi] demo_geo_Vec3 has it");
static_assert(offsetof(demo::geo::Vec3, z) == offsetof(demo_geo_Vec3_fascon, z), "cpp_bridge: demo::geo::Vec3::z is not where #[stable_abi] demo_geo_Vec3 has it");

static_assert(sizeof(demo::Mode) == sizeof(uint8_t), "cpp_bridge: enum demo::Mode crosses as u8");

namespace {

// いま捕まえている例外 → FaultError の番号（上から順。派生クラスが先） / the exception being handled → a FaultError
// code (top to bottom; derived classes first)
int32_t fault_of_exception() noexcept {
    try {
        throw;
    } catch (const demo::Frozen &) {
        return 16;  // EBUSY
    } catch (const std::bad_alloc &) {
        return 12;  // ENOMEM
    } catch (const std::invalid_argument &) {
        return 22;  // EINVAL
    } catch (const std::domain_error &) {
        return 22;  // EINVAL
    } catch (const std::length_error &) {
        return 22;  // EINVAL
    } catch (const std::out_of_range &) {
        return 22;  // EINVAL
    } catch (const std::logic_error &) {
        return 22;  // EINVAL
    } catch (const std::overflow_error &) {
        return 75;  // EOVERFLOW
    } catch (const std::underflow_error &) {
        return 75;  // EOVERFLOW
    } catch (const std::range_error &) {
        return 75;  // EOVERFLOW
    } catch (const std::runtime_error &) {
        return 5;  // EIO
    } catch (const std::exception &) {
        return 5;  // EIO
    } catch (...) {
        return 5;  // EIO
    }
}

// ───── demo::Counter: 8 スロット / 8 slots ─────
constexpr uint32_t demo_Counter_CAP = 8u;
alignas(demo::Counter) unsigned char demo_Counter_store[demo_Counter_CAP][sizeof(demo::Counter)];
bool demo_Counter_live[demo_Counter_CAP];

// 生きているスロットのオブジェクト（無効なら 0x000D で止める） / the object of a live slot (0x000D when invalid)
demo::Counter *demo_Counter_at(uint32_t slot) {
    if (slot >= demo_Counter_CAP || !demo_Counter_live[slot]) {
        fascon_plat_kernel_panic(FASCON_PANIC_STALE_ID, "cpp_bridge demo::Counter: a slot that holds no object");
    }
    return std::launder(reinterpret_cast<demo::Counter *>(demo_Counter_store[slot]));
}

// 空いているスロット（無ければ -1） / a free slot (-1 when there is none)
int64_t demo_Counter_free_slot() {
    for (uint32_t i = 0; i < demo_Counter_CAP; i++) {
        if (!demo_Counter_live[i]) {
            return static_cast<int64_t>(i);
        }
    }
    return -1;
}

// ───── demo::RingF4: 4 スロット / 4 slots ─────
constexpr uint32_t demo_RingF4_CAP = 4u;
alignas(demo::RingF4) unsigned char demo_RingF4_store[demo_RingF4_CAP][sizeof(demo::RingF4)];
bool demo_RingF4_live[demo_RingF4_CAP];

// 生きているスロットのオブジェクト（無効なら 0x000D で止める） / the object of a live slot (0x000D when invalid)
demo::RingF4 *demo_RingF4_at(uint32_t slot) {
    if (slot >= demo_RingF4_CAP || !demo_RingF4_live[slot]) {
        fascon_plat_kernel_panic(FASCON_PANIC_STALE_ID, "cpp_bridge demo::RingF4: a slot that holds no object");
    }
    return std::launder(reinterpret_cast<demo::RingF4 *>(demo_RingF4_store[slot]));
}

// 空いているスロット（無ければ -1） / a free slot (-1 when there is none)
int64_t demo_RingF4_free_slot() {
    for (uint32_t i = 0; i < demo_RingF4_CAP; i++) {
        if (!demo_RingF4_live[i]) {
            return static_cast<int64_t>(i);
        }
    }
    return -1;
}

}  // namespace

extern "C" {

// ════ demo::Counter ════

// Counter(std::int64_t start)
// → スロットの番号（0〜7）か -errno / the slot number (0..7) or -errno
int64_t counter_bridge__bridge_demo_Counter_new(int64_t start) {
    const int64_t cpp_slot = demo_Counter_free_slot();
    if (cpp_slot < 0) {
        return -12;  // ENOMEM: スロットが満杯 / the slots are full
    }
    try {
        ::new (static_cast<void *>(demo_Counter_store[cpp_slot])) demo::Counter(start);
    } catch (...) {
        return -fault_of_exception();
    }
    demo_Counter_live[cpp_slot] = true;
    return cpp_slot;
}

// void add(std::int64_t delta)
// → 0 = 成功、ほか = FaultError の番号 / 0 = success, others = a FaultError code
int32_t counter_bridge__bridge_demo_Counter_add_i64(uint32_t cpp_slot, int64_t delta) {
    demo::Counter *self = demo_Counter_at(cpp_slot);
    try {
        self->add(delta);
    } catch (...) {
        return fault_of_exception();
    }
    return 0;
}

// void add(double delta)
// → 0 = 成功、ほか = FaultError の番号 / 0 = success, others = a FaultError code
int32_t counter_bridge__bridge_demo_Counter_add_f64(uint32_t cpp_slot, double delta) {
    demo::Counter *self = demo_Counter_at(cpp_slot);
    try {
        self->add(delta);
    } catch (...) {
        return fault_of_exception();
    }
    return 0;
}

// std::int64_t value() const noexcept
int64_t counter_bridge__bridge_demo_Counter_value(uint32_t cpp_slot) {
    const demo::Counter *self = demo_Counter_at(cpp_slot);
    return self->value();
}

// void set_mode(Mode m) noexcept
void counter_bridge__bridge_demo_Counter_set_mode(uint32_t cpp_slot, uint8_t m) {
    demo::Counter *self = demo_Counter_at(cpp_slot);
    self->set_mode(static_cast<demo::Mode>(m));
}

// Mode mode() const noexcept
uint8_t counter_bridge__bridge_demo_Counter_mode(uint32_t cpp_slot) {
    const demo::Counter *self = demo_Counter_at(cpp_slot);
    return static_cast<uint8_t>(self->mode());
}

// std::uint64_t checksum(std::span<const std::uint8_t> bytes) const noexcept
uint64_t counter_bridge__bridge_demo_Counter_checksum(uint32_t cpp_slot, const f20_slice_t *bytes) {
    const demo::Counter *self = demo_Counter_at(cpp_slot);
    return self->checksum(std::span<const std::uint8_t>(bytes->p, static_cast<std::size_t>(bytes->n)));
}

// void fill(std::span<std::uint8_t> out) const noexcept
void counter_bridge__bridge_demo_Counter_fill(uint32_t cpp_slot, f20_slice_t *out) {
    const demo::Counter *self = demo_Counter_at(cpp_slot);
    self->fill(std::span<std::uint8_t>(out->p, static_cast<std::size_t>(out->n)));
}

// double mean(const float *values, std::size_t count) const
// → 0 = 成功、ほか = FaultError の番号 / 0 = success, others = a FaultError code
int32_t counter_bridge__bridge_demo_Counter_mean(uint32_t cpp_slot, const float *values, double *cpp_out) {
    const demo::Counter *self = demo_Counter_at(cpp_slot);
    try {
        *cpp_out = self->mean(values, static_cast<std::size_t>(4));
    } catch (...) {
        return fault_of_exception();
    }
    return 0;
}

// geo::Vec3 position() const noexcept
void counter_bridge__bridge_demo_Counter_position(uint32_t cpp_slot, demo::geo::Vec3 *cpp_out) {
    const demo::Counter *self = demo_Counter_at(cpp_slot);
    *cpp_out = self->position();
}

// void move_by(const geo::Vec3 &d) noexcept
void counter_bridge__bridge_demo_Counter_move_by(uint32_t cpp_slot, const demo::geo::Vec3 *d) {
    demo::Counter *self = demo_Counter_at(cpp_slot);
    self->move_by(*d);
}

// static std::int64_t live() noexcept
int64_t counter_bridge__bridge_demo_Counter_live(void) {
    return demo::Counter::live();
}

// ~Counter()
void counter_bridge__bridge_demo_Counter_delete(uint32_t cpp_slot) {
    demo::Counter *self = demo_Counter_at(cpp_slot);
    std::destroy_at(self);
    demo_Counter_live[cpp_slot] = false;
}

// ════ demo::RingF4 ════

// RingF4() noexcept
// → スロットの番号（0〜3）か -errno / the slot number (0..3) or -errno
int64_t counter_bridge__bridge_demo_RingF4_new(void) {
    const int64_t cpp_slot = demo_RingF4_free_slot();
    if (cpp_slot < 0) {
        return -12;  // ENOMEM: スロットが満杯 / the slots are full
    }
    ::new (static_cast<void *>(demo_RingF4_store[cpp_slot])) demo::RingF4();
    demo_RingF4_live[cpp_slot] = true;
    return cpp_slot;
}

// void push(float v) noexcept
void counter_bridge__bridge_demo_RingF4_push(uint32_t cpp_slot, float v) {
    demo::RingF4 *self = demo_RingF4_at(cpp_slot);
    self->push(v);
}

// float sum() const noexcept
float counter_bridge__bridge_demo_RingF4_sum(uint32_t cpp_slot) {
    const demo::RingF4 *self = demo_RingF4_at(cpp_slot);
    return self->sum();
}

// int size() const noexcept
int32_t counter_bridge__bridge_demo_RingF4_size(uint32_t cpp_slot) {
    const demo::RingF4 *self = demo_RingF4_at(cpp_slot);
    return static_cast<int32_t>(self->size());
}

// ~RingF4()
void counter_bridge__bridge_demo_RingF4_delete(uint32_t cpp_slot) {
    demo::RingF4 *self = demo_RingF4_at(cpp_slot);
    std::destroy_at(self);
    demo_RingF4_live[cpp_slot] = false;
}

}  // extern "C"
