// counter.cpp — demo::Counter の実装（ふつうの C++。Fascon のことは何も知らない） / the implementation of demo::Counter
// (ordinary C++ that knows nothing about Fascon)
#include "counter.hpp"

#include <cmath>
#include <cstdio>
#include <limits>

namespace demo {

std::int64_t Counter::live_ = 0;

Counter::Counter(std::int64_t start) : value_(start), mode_(Mode::Counting), pos_{0.0, 0.0, 0.0} {
    if (start < 0) {
        throw std::invalid_argument("Counter: start must not be negative");
    }
    live_++;
    std::printf("[C++] Counter(%lld) constructed\n", static_cast<long long>(start));
}

Counter::~Counter() {
    live_--;
    std::printf("[C++] Counter(%lld) destroyed\n", static_cast<long long>(value_));
}

void Counter::add(std::int64_t delta) {
    if (mode_ == Mode::Frozen) {
        throw Frozen("Counter: frozen");
    }
    if ((delta > 0 && value_ > std::numeric_limits<std::int64_t>::max() - delta) || (delta < 0 && value_ < std::numeric_limits<std::int64_t>::min() - delta)) {
        throw std::overflow_error("Counter: overflow");
    }
    value_ += delta;
}

void Counter::add(double delta) { add(static_cast<std::int64_t>(std::llround(delta))); }

std::int64_t Counter::value() const noexcept { return value_; }

void Counter::set_mode(Mode m) noexcept { mode_ = m; }

Mode Counter::mode() const noexcept { return mode_; }

std::uint64_t Counter::checksum(std::span<const std::uint8_t> bytes) const noexcept {
    std::uint64_t h = 1469598103934665603ull;  // FNV-1a
    for (std::uint8_t b : bytes) {
        h = (h ^ b) * 1099511628211ull;
    }
    return h;
}

void Counter::fill(std::span<std::uint8_t> out) const noexcept {
    for (std::size_t i = 0; i < out.size(); i++) {
        out[i] = static_cast<std::uint8_t>(value_ + static_cast<std::int64_t>(i));
    }
}

double Counter::mean(const float *values, std::size_t count) const {
    if (count == 0) {
        throw std::domain_error("Counter: mean of nothing");
    }
    double s = 0.0;
    for (std::size_t i = 0; i < count; i++) {
        s += values[i];
    }
    return s / static_cast<double>(count);
}

geo::Vec3 Counter::position() const noexcept { return pos_; }

void Counter::move_by(const geo::Vec3 &d) noexcept {
    pos_.x += d.x;
    pos_.y += d.y;
    pos_.z += d.z;
}

std::int64_t Counter::live() noexcept { return live_; }

}  // namespace demo
