// tricky.cpp — tricky.hpp の実装 / the implementation of tricky.hpp
#include "tricky.hpp"
namespace shapes::v2 {
Widget::Widget(int a, double b) : w_(a), h_(2), ratio_(b) {}
std::string Widget::name() const { return "w"; }
void Widget::take(const std::vector<int> &) {}
void Widget::scale(int &factor) noexcept { w_ *= factor; factor = 0; }
void Widget::blit(const uint16_t *pix, std::size_t count) noexcept { for (std::size_t i = 0; i < count; i++) w_ += pix[i]; }
Widget &Widget::operator+=(int x) noexcept { w_ += x; return *this; }
}
