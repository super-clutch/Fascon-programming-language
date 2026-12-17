// tricky.hpp — tools/cpp_bridge.py の読み取りの試験（既定の引数・属性・入れ子の列挙・演算子・コピー・持ち出せない戻り値・
// テンプレート・多重継承・仮想基底） / a parsing test for tools/cpp_bridge.py (default arguments, attributes, nested enums,
// operators, copies, results that cannot cross, templates, multiple inheritance, virtual bases)
#pragma once
#include <cstdint>
#include <string>
#include <vector>
namespace shapes::v2 {
template <typename T> class Box { public: explicit Box(T v) : v_(v) {} T get() const noexcept { return v_; } private: T v_; };
struct A { virtual ~A() = default; };
struct B { int b; };
class Multi : public A, public B { public: Multi() = default; };
class VB : virtual public A { public: VB() {} };
class Widget final {
public:
    Widget() noexcept = default;
    Widget(int a, double b = 2.0);
    Widget(const Widget &) = default;
    [[nodiscard]] int area() const noexcept { return w_ * h_; }
    const int *raw() const noexcept { return &w_; }
    std::string name() const;
    void take(const std::vector<int> &v);
    void scale(int &factor) noexcept;
    void blit(const uint16_t *pix, std::size_t count) noexcept;
    Widget &operator+=(int x) noexcept;
    friend bool operator==(const Widget &, const Widget &);
    static constexpr int kMax = 4;
    enum class Kind : int16_t { Small = -1, Big = 1 << 3, Huge };
    struct Inner { int q; };
private:
    int w_ = 1, h_{2};
    double ratio_ = 0.5;
};
// 別のつないだクラスを参照で受け取る / takes another bridged class by reference
class Canvas {
public:
    Canvas() noexcept = default;
    void paint(const Widget &w) noexcept { painted_ += w.area(); }
    int painted() const noexcept { return painted_; }
private:
    int painted_ = 0;
};
}
