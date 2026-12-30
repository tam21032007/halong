<div align="center">

<img src="package/content/Assets/logo.png" width="88" alt="Logo Halong">

# Halong

**Đảo ở trên, dock kính ở dưới, cùng menu Bắt đầu, tìm kiếm và Alt+Tab riêng cho Windows 11.**

[![Tải về](https://img.shields.io/github/v/release/tam21032007/halong?label=T%E1%BA%A3i%20v%E1%BB%81&color=2ea44f)](https://github.com/tam21032007/halong/releases/latest)
[![GPL-3.0](https://img.shields.io/badge/licence-GPL--3.0--only-blue)](LICENSE)

![Alt+Tab của Halong: các cửa sổ bay vào thẻ, thẻ được chọn lớn ở giữa](docs/pictures/alt-tab-luot.gif)

</div>

Halong đặt một **đảo** nhỏ ở mép trên màn hình và một **dock** bằng kính thay cho
thanh tác vụ. Tên lấy theo vịnh Hạ Long: mặt nước có nhiều đảo nhỏ.

- **Nhẹ.** Một file khoảng 5 MB, viết bằng Rust. Lúc nghỉ gần như không tốn CPU.
- **Riêng tư.** Không tài khoản, không theo dõi. Dữ liệu nằm trong một thư mục trên máy bạn.
- **Tắt được từng phần.** Phần nào không thích thì tắt trong Cài đặt, Windows trở lại như cũ.
- **Có tiếng Việt** và 13 ngôn ngữ khác.

## Tải và cài

1. Tải **[Halong-Setup.exe](https://github.com/tam21032007/halong/releases/latest/download/Halong-Setup.exe)** rồi mở lên.
2. Windows có thể hiện bảng xanh hoặc đỏ **"Windows protected your PC"** ("Windows đã bảo vệ PC
   của bạn"). Bảng này hiện với mọi chương trình mới chưa mua chứng chỉ ký, không phải là có virus.
   Bấm dòng chữ nhỏ **More info** (Thông tin thêm), rồi nút **Run anyway** (Vẫn chạy).
3. Chọn thư mục nếu muốn, bấm **Cài đặt**. Không cần quyền quản trị viên.
4. Muốn thấy thông báo của Windows trên đảo thì Windows hỏi quyền một lần, bấm **Có**.
   Bấm **Không** thì mọi thứ khác vẫn chạy.

Cần Windows 11 bản x64. Windows 10 từ bản 2004 có thể chạy nhưng chưa được thử kỹ.

**Cập nhật:** mỗi giờ Halong hỏi GitHub một lần, có bản mới thì tải sẵn và báo cho bạn,
bấm một cái là cài. Tắt ở **Cài đặt, Chung, Tìm bản cập nhật**. Bản tải về phải có đúng
chữ ký của Halong mới được cài.

**Gỡ:** Cài đặt của Windows, Ứng dụng, Ứng dụng đã cài đặt, Halong, Gỡ cài đặt. Thanh tác
vụ của Windows trở lại, dữ liệu giữ hay xóa tùy bạn. Lỡ thanh tác vụ không hiện, bấm Win+R
và chạy `halong.exe --restore` trong thư mục đã cài.

## Có gì

| | |
|---|---|
| **Đảo** | Nhạc đang phát, thông báo, hẹn giờ, lịch, việc cần làm, ghi chú, bảng nhớ tạm. Có cửa sổ phóng to thì thu thành một vạch mỏng. |
| **Dock** | Icon ứng dụng, CPU, RAM, mạng, pin, đồng hồ. Bấm vào Wi-Fi, âm thanh hay đồng hồ thì chính miếng kính đó mở ra thành bảng. Tự ẩn được. |
| **Bắt đầu và tìm kiếm** | Mở cạnh các icon, tìm ứng dụng, file, tính toán, đổi đơn vị. |
| **Alt+Tab** | Cửa sổ thu nhỏ từ đúng chỗ của nó, lướt qua thành thẻ, thả tay thì bay về. |
| **Mọi cửa sổ** | Ctrl+Alt+W hiện hết cửa sổ thành lưới, chạm để chọn. Gán được cho vuốt 3 ngón trên bàn di chuột. |
| **Bảng nhớ tạm** | Win+V: chữ, ảnh, file đã chép. Mục từ trình quản lý mật khẩu được giữ kín. |
| **Kính** | Kính mờ hoặc kính lỏng, sáng hoặc tối. |

Bàn phím hỏng phím Windows? **Cài đặt, Phím tắt** cho Alt phải, Alt trái hoặc Ctrl phải làm thay.
Win + dấu phẩy (hay Alt phải + dấu phẩy, nếu phím đó làm thay) mở Cài đặt, bấm lần nữa thì đóng.

## Những gì đi ra mạng

Chỉ có các mục dưới đây. Không gửi gì về bạn hay file của bạn.

| Dịch vụ | Khi nào | Nhận được gì |
|---|---|---|
| GitHub | mỗi giờ, khi bật Tìm bản cập nhật | yêu cầu xem bản mới nhất |
| Open-Meteo | sau khi bạn nhập một nơi để xem thời tiết | tên nơi đó |
| GitHub | sau khi bạn nhập một tên để xem đóng góp | tên đó |
| Wallhaven, Picsum, Bing | khi mở tab Hình nền, hoặc bật đổi hình mỗi ngày | mục bạn xem |
| LRCLIB | khi bật lời bài hát đồng bộ (mặc định tắt) | tên bài và ca sĩ |
| Lịch của bạn | mỗi nửa giờ, sau khi bạn dán liên kết lịch | yêu cầu lấy lịch đó |
| Trang tìm kiếm | khi bạn chọn tìm trên web | chữ bạn gõ |

Dữ liệu nằm trong thư mục `data` cạnh `halong.exe`. Lần đầu mở, nếu máy có Smooth thì
Halong hỏi có lấy cài đặt của nó không.

## Tự build

Cần [Rust](https://rustup.rs) và Visual Studio C++ build tools.

```powershell
cargo test
cargo build --release
```

`target\release\halong.exe` là ứng dụng, đổi tên thành `Halong-Setup.exe` thì là bộ cài.
Code được sắp xếp thế nào: [CLAUDE.md](CLAUDE.md).

## English

Halong puts a small island at the top of the screen and a glass dock in the place of
Windows' taskbar, with its own Start, Search and Alt+Tab. It is one program made out of
[PixelPerch](https://github.com/Rover1218/PixelPerch) and
[Smooth](https://github.com/fursonek/smooth), changed since; the makers of both have nothing
to do with this version. Download `Halong-Setup.exe` from the
[newest release](https://github.com/tam21032007/halong/releases/latest); the language is
chosen in Settings, General.

## Nguồn gốc và giấy phép

Halong được ghép từ hai chương trình nguồn mở và sửa tiếp từ tháng 12 năm 2026:
**PixelPerch** của Rover1218 (MIT) và **Smooth** của các tác giả Smooth (GPL-3.0). Cả
chương trình theo giấy phép [GPL-3.0-only](LICENSE). Chi tiết ở [NOTICE.md](NOTICE.md),
[LICENSES/PixelPerch-MIT.txt](LICENSES/PixelPerch-MIT.txt) và
[THIRD-PARTY.txt](THIRD-PARTY.txt). Tác giả hai chương trình đó không liên quan đến bản
này, có lỗi xin đừng báo cho họ. Halong không liên quan đến Microsoft hay Apple.
