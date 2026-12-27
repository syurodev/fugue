# Logo Fugue — Ba nhánh

Ba dòng chảy gặp nhau ở giữa một khối: nhiều agent, một việc chung. Không dùng hình ảnh âm nhạc.

## Chọn file

| Cần | File |
| --- | --- |
| Logo ngang (mặc định) | `svg/fugue-horizontal.svg` |
| Logo dọc | `svg/fugue-stacked.svg` |
| Chỉ ký hiệu, từ 48 px trở lên | `svg/fugue-symbol.svg` |
| Ký hiệu 20–47 px | `svg/fugue-symbol-small.svg` |
| Ký hiệu dưới 20 px | `svg/fugue-symbol-16.svg` |
| Chỉ chữ | `svg/fugue-wordmark.svg` |
| Nền tối | file cùng tên có đuôi `-white` |
| PNG nền trong suốt | `png/` |
| App icon macOS | `app-icon/fugue.icns` (nguồn: `app-icon/fugue-app-icon.svg`) |
| App icon Linux | `app-icon/linux/<cỡ>/fugue.png` |
| Favicon và web icon | `web/` (thẻ `<head>` trong `web/head-snippet.html`) |
| Bảng mockup | `presentation/board.html` |

App icon mặc định là nền tối, ký hiệu sáng. Bản nền sáng có đuôi `-light`.

## Màu

Logo đơn sắc, lấy đúng hai màu nền và chữ của giao diện tối.

| Tên | HEX | RGB | CMYK (ước lượng) |
| --- | --- | --- | --- |
| Ink | `#111111` | 17, 17, 17 | 0, 0, 0, 93 |
| Paper | `#F0F0F2` | 240, 240, 242 | 1, 1, 0, 5 |

Chưa gán mã Pantone.

## Khoảng trống và cỡ tối thiểu

- Chừa quanh logo một khoảng bằng nửa chiều cao ký hiệu.
- Logo ngang: rộng ít nhất 96 px hoặc 25 mm.
- Logo dọc: rộng ít nhất 64 px hoặc 18 mm.
- Ký hiệu: dùng đúng bản theo cỡ ở bảng trên, không thu nhỏ bản chuẩn xuống dưới 48 px.

## Nền được dùng

- Ink trên nền trắng hoặc nền sáng.
- Paper trên nền Ink hoặc nền tối.
- Trên ảnh: đặt logo trên một khối đặc, không đặt thẳng lên chỗ nhiều chi tiết.

## Không làm

- Không xoay, lật, kéo méo hay đổi khoảng cách giữa ký hiệu và chữ.
- Không thêm màu, gradient, bóng đổ hay viền.
- Không tô riêng từng nhánh một màu.
- Không gõ lại chữ "fugue" bằng font: chữ được vẽ thành path riêng.

## Còn mở

- Chưa tra trùng nhãn hiệu. Cần làm trước khi công bố.
- "by SynX" chưa có trong file logo.
- App đã đặt icon cho cửa sổ (X11) và app id `fugue-desktop`. Chưa có gói cài đặt (file `.desktop` trên Linux, `.icns` trên macOS), nên dock trên Wayland và macOS chưa hiện icon.
- Chưa có chuyển động.
