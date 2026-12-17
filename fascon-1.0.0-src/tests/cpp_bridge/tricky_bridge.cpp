// tricky_bridge.cpp — tools/cpp_bridge.py (Fascon 1.0.0) が tricky.bridge.json から作った C++ 側のグルー。手で直さない
// tricky_bridge.cpp — the C++ glue made by tools/cpp_bridge.py (Fascon 1.0.0) from tricky.bridge.json; do not edit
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
// 翻訳 / build: c++ -std=c++17 -c tricky_bridge.cpp -I<the folder of fascon2_rt.h> -I<the folder of the headers>

#include "tricky.hpp"

#include <cstddef>
#include <cstdint>
#include <exception>
#include <memory>
#include <new>
#include <stdexcept>
#include <type_traits>

#include "fascon2_rt.h"  // f20_slice_t・fascon_plat_kernel_panic・FASCON_PANIC_STALE_ID（C のリンケージ / C linkage）

// 幅が処理系で変わる型の確認（data/cpp_bridge_types.json の size） / checks for types whose width depends on the
// platform (size in data/cpp_bridge_types.json)
static_assert(sizeof(int) == 4, "cpp_bridge: int must be 4 bytes (data/cpp_bridge_types.json)");
static_assert(sizeof(std::size_t) == 8, "cpp_bridge: std::size_t must be 8 bytes (data/cpp_bridge_types.json)");

static_assert(sizeof(shapes::v2::Widget::Kind) == sizeof(int16_t), "cpp_bridge: enum shapes::v2::Widget::Kind crosses as i16");

namespace {

// いま捕まえている例外 → FaultError の番号（上から順。派生クラスが先） / the exception being handled → a FaultError
// code (top to bottom; derived classes first)
int32_t fault_of_exception() noexcept {
    try {
        throw;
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

// ───── shapes::v2::Widget: 2 スロット / 2 slots ─────
constexpr uint32_t shapes_v2_Widget_CAP = 2u;
alignas(shapes::v2::Widget) unsigned char shapes_v2_Widget_store[shapes_v2_Widget_CAP][sizeof(shapes::v2::Widget)];
bool shapes_v2_Widget_live[shapes_v2_Widget_CAP];

// 生きているスロットのオブジェクト（無効なら 0x000D で止める） / the object of a live slot (0x000D when invalid)
shapes::v2::Widget *shapes_v2_Widget_at(uint32_t slot) {
    if (slot >= shapes_v2_Widget_CAP || !shapes_v2_Widget_live[slot]) {
        fascon_plat_kernel_panic(FASCON_PANIC_STALE_ID, "cpp_bridge shapes::v2::Widget: a slot that holds no object");
    }
    return std::launder(reinterpret_cast<shapes::v2::Widget *>(shapes_v2_Widget_store[slot]));
}

// 空いているスロット（無ければ -1） / a free slot (-1 when there is none)
int64_t shapes_v2_Widget_free_slot() {
    for (uint32_t i = 0; i < shapes_v2_Widget_CAP; i++) {
        if (!shapes_v2_Widget_live[i]) {
            return static_cast<int64_t>(i);
        }
    }
    return -1;
}

// ───── shapes::v2::Canvas: 1 スロット / 1 slots ─────
constexpr uint32_t shapes_v2_Canvas_CAP = 1u;
alignas(shapes::v2::Canvas) unsigned char shapes_v2_Canvas_store[shapes_v2_Canvas_CAP][sizeof(shapes::v2::Canvas)];
bool shapes_v2_Canvas_live[shapes_v2_Canvas_CAP];

// 生きているスロットのオブジェクト（無効なら 0x000D で止める） / the object of a live slot (0x000D when invalid)
shapes::v2::Canvas *shapes_v2_Canvas_at(uint32_t slot) {
    if (slot >= shapes_v2_Canvas_CAP || !shapes_v2_Canvas_live[slot]) {
        fascon_plat_kernel_panic(FASCON_PANIC_STALE_ID, "cpp_bridge shapes::v2::Canvas: a slot that holds no object");
    }
    return std::launder(reinterpret_cast<shapes::v2::Canvas *>(shapes_v2_Canvas_store[slot]));
}

// 空いているスロット（無ければ -1） / a free slot (-1 when there is none)
int64_t shapes_v2_Canvas_free_slot() {
    for (uint32_t i = 0; i < shapes_v2_Canvas_CAP; i++) {
        if (!shapes_v2_Canvas_live[i]) {
            return static_cast<int64_t>(i);
        }
    }
    return -1;
}

}  // namespace

extern "C" {

// ════ shapes::v2::Widget ════

// Widget() noexcept
// → スロットの番号（0〜1）か -errno / the slot number (0..1) or -errno
int64_t tricky_bridge__bridge_shapes_v2_Widget_new_void(void) {
    const int64_t cpp_slot = shapes_v2_Widget_free_slot();
    if (cpp_slot < 0) {
        return -12;  // ENOMEM: スロットが満杯 / the slots are full
    }
    ::new (static_cast<void *>(shapes_v2_Widget_store[cpp_slot])) shapes::v2::Widget();
    shapes_v2_Widget_live[cpp_slot] = true;
    return cpp_slot;
}

// Widget(int a, double b)
// → スロットの番号（0〜1）か -errno / the slot number (0..1) or -errno
int64_t tricky_bridge__bridge_shapes_v2_Widget_new_i32_f64(int32_t a, double b) {
    const int64_t cpp_slot = shapes_v2_Widget_free_slot();
    if (cpp_slot < 0) {
        return -12;  // ENOMEM: スロットが満杯 / the slots are full
    }
    try {
        ::new (static_cast<void *>(shapes_v2_Widget_store[cpp_slot])) shapes::v2::Widget(static_cast<int>(a), b);
    } catch (...) {
        return -fault_of_exception();
    }
    shapes_v2_Widget_live[cpp_slot] = true;
    return cpp_slot;
}

// int area() const noexcept
int32_t tricky_bridge__bridge_shapes_v2_Widget_area(uint32_t cpp_slot) {
    const shapes::v2::Widget *self = shapes_v2_Widget_at(cpp_slot);
    return static_cast<int32_t>(self->area());
}

// void scale(int &factor) noexcept
void tricky_bridge__bridge_shapes_v2_Widget_scale(uint32_t cpp_slot, int32_t *factor) {
    shapes::v2::Widget *self = shapes_v2_Widget_at(cpp_slot);
    self->scale(*reinterpret_cast<int *>(factor));
}

// void blit(const uint16_t *pix, std::size_t count) noexcept
void tricky_bridge__bridge_shapes_v2_Widget_blit(uint32_t cpp_slot, const uint16_t *pix) {
    shapes::v2::Widget *self = shapes_v2_Widget_at(cpp_slot);
    self->blit(pix, static_cast<std::size_t>(8));
}

// ~Widget()
void tricky_bridge__bridge_shapes_v2_Widget_delete(uint32_t cpp_slot) {
    shapes::v2::Widget *self = shapes_v2_Widget_at(cpp_slot);
    std::destroy_at(self);
    shapes_v2_Widget_live[cpp_slot] = false;
}

// ════ shapes::v2::Canvas ════

// Canvas() noexcept
// → スロットの番号（0〜0）か -errno / the slot number (0..0) or -errno
int64_t tricky_bridge__bridge_shapes_v2_Canvas_new(void) {
    const int64_t cpp_slot = shapes_v2_Canvas_free_slot();
    if (cpp_slot < 0) {
        return -12;  // ENOMEM: スロットが満杯 / the slots are full
    }
    ::new (static_cast<void *>(shapes_v2_Canvas_store[cpp_slot])) shapes::v2::Canvas();
    shapes_v2_Canvas_live[cpp_slot] = true;
    return cpp_slot;
}

// void paint(const Widget &w) noexcept
void tricky_bridge__bridge_shapes_v2_Canvas_paint(uint32_t cpp_slot, uint32_t w) {
    shapes::v2::Canvas *self = shapes_v2_Canvas_at(cpp_slot);
    self->paint(*shapes_v2_Widget_at(w));
}

// int painted() const noexcept
int32_t tricky_bridge__bridge_shapes_v2_Canvas_painted(uint32_t cpp_slot) {
    const shapes::v2::Canvas *self = shapes_v2_Canvas_at(cpp_slot);
    return static_cast<int32_t>(self->painted());
}

// ~Canvas()
void tricky_bridge__bridge_shapes_v2_Canvas_delete(uint32_t cpp_slot) {
    shapes::v2::Canvas *self = shapes_v2_Canvas_at(cpp_slot);
    std::destroy_at(self);
    shapes_v2_Canvas_live[cpp_slot] = false;
}

}  // extern "C"
