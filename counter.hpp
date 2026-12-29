// counter.hpp — C++ の側（ふつうの C++20 のクラス。Fascon のことは何も知らない） / the C++ side (an ordinary C++20 class
// that knows nothing about Fascon)
//
// tools/cpp_bridge.py がこのヘッダーを読み、counter.bridge.json に書いたものだけを Fascon へつなぐ:
// tools/cpp_bridge.py reads this header and bridges only what counter.bridge.json lists:
//   Tier 1: demo::Counter の生成・破棄・メンバー関数、POD 構造体 demo::geo::Vec3、enum class demo::Mode、名前空間
//           construction, destruction and member functions of demo::Counter, the POD struct demo::geo::Vec3, the enum
//           class demo::Mode, namespaces
//   Tier 2: std::span とポインタ + 長さ（ゼロコピーのビュー）、例外（Result<T, FaultError> になる）、多重定義、
//           using の別名で具象化したテンプレート demo::RingF4
//           std::span and pointer + length (zero-copy views), exceptions (they become Result<T, FaultError>), overloads,
//           and the class template made concrete by a using alias, demo::RingF4
#pragma once

#include <cstddef>
#include <cstdint>
#include <span>
#include <stdexcept>

namespace demo {

namespace geo {
// POD 構造体: Fascon 側では #[stable_abi] の構造体 demo_geo_Vec3 / a POD struct: #[stable_abi] demo_geo_Vec3 in Fascon
struct Vec3 {
    double x;
    double y;
    double z;
};
}  // namespace geo

// enum class: Fascon 側では u8 の定数 demo_Mode_Idle など / u8 constants such as demo_Mode_Idle in Fascon
enum class Mode : std::uint8_t { Idle = 0, Counting = 1, Frozen = 2 };

// 自分で定義した例外（counter.bridge.json の "exceptions" で EBUSY に写す） / a user-defined exception (mapped to EBUSY
// by "exceptions" in counter.bridge.json)
struct Frozen : std::runtime_error {
    explicit Frozen(const char *what) : std::runtime_error(what) {}
};

// 状態を持つオブジェクト / a stateful object
class Counter {
public:
    explicit Counter(std::int64_t start);  // start < 0 なら std::invalid_argument / std::invalid_argument when start < 0
    ~Counter();

    void add(std::int64_t delta);  // あふれは std::overflow_error、Frozen のときは demo::Frozen / std::overflow_error on overflow, demo::Frozen when frozen
    void add(double delta);        // 多重定義 → add_i64 / add_f64 / an overload → add_i64 / add_f64
    std::int64_t value() const noexcept;

    void set_mode(Mode m) noexcept;
    Mode mode() const noexcept;

    std::uint64_t checksum(std::span<const std::uint8_t> bytes) const noexcept;  // &[u8]
    void fill(std::span<std::uint8_t> out) const noexcept;                         // &mut [u8]
    double mean(const float *values, std::size_t count) const;                     // &[f32; 4]（長さは定義ファイル / length from the definition）

    geo::Vec3 position() const noexcept;           // POD の戻り値 / a POD result
    void move_by(const geo::Vec3 &d) noexcept;     // POD の引数 / a POD parameter

    static std::int64_t live() noexcept;           // 静的メンバー関数 / a static member function

private:
    std::int64_t value_;
    Mode mode_;
    geo::Vec3 pos_;
    static std::int64_t live_;
};

// クラステンプレート（特殊化していないままは対象外。下の using で具象化したものだけをつなぐ）
// a class template (out of scope as it is; only the instance made concrete by the using below is bridged)
template <typename T, int N>
class Ring {
public:
    Ring() noexcept : head_(0), size_(0) {}
    void push(T v) noexcept {
        data_[head_] = v;
        head_ = (head_ + 1) % N;
        if (size_ < N) {
            size_++;
        }
    }
    T sum() const noexcept {
        T s = 0;
        for (int i = 0; i < size_; i++) {
            s += data_[i];
        }
        return s;
    }
    int size() const noexcept { return size_; }

private:
    T data_[N]{};
    int head_;
    int size_;
};

using RingF4 = Ring<float, 4>;

}  // namespace demo
