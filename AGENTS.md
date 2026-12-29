# AGENTS.md — Điều phối subagent

Mục tiêu: ít token, nhanh. Mỗi subagent khởi động lạnh và tự đọc lại ngữ cảnh, nên chỉ gọi khi nó rẻ hơn tự làm.

## 1. Effort Gate
Chỉ dùng `low`, `medium`, `high`. Cấm `max` và `ultrathink`. Xét theo rủi ro trước, số file sau; khớp nhiều tầng thì lấy tầng cao nhất.

- **Tier 3 (nặng):** đụng `unsafe`/FFI (`platform_*.rs`, `cef_backend/`), giải mã dữ liệu Chrome, kho khóa, ẩn danh, lược đồ SQLite, bất đồng bộ/race, workflow phát hành; hoặc sửa hơn 5 file; hoặc `/pipeline`.
  `searcher` → `planner` → `editor` → `tester` → `reviewer`.
- **Tier 2 (vừa):** đụng từ 2 crate trở lên, hoặc 3–5 file.
  `searcher` (bỏ nếu đã biết vị trí) → `editor` → `scripts/check.sh`.
- **Tier 1 (nhẹ):** 1–2 file trong một crate, lỗi rõ chỗ.
  Agent chính tự sửa rồi chạy `scripts/check.sh`, không gọi subagent.

Chỉ sửa tài liệu hoặc cấu hình agent thì là Tier 1 dù mấy file, và không cần `check.sh`.

## 2. Luật khi gọi subagent
- Prompt chỉ gồm: `Goal` (1–2 câu), `Targets` (`file:dòng`, bỏ trống nếu chưa biết), `Constraints` (ràng buộc hoặc đoạn kế hoạch cần thiết). Không chép lịch sử trò chuyện.
- Effort cố định theo frontmatter của từng agent; viết "Thinking: high" trong prompt không làm đổi effort.
- Việc độc lập thì gọi song song.
- Kế hoạch dài trên 25 dòng: lưu `.claude/tmp/plan.md`, chỉ truyền đường dẫn.
- Kiểm tra lỗi thì sửa tối đa 2 vòng; vẫn lỗi thì dừng và báo người dùng. Reviewer cũng chỉ trả về sửa tối đa 2 lần.
- `tester` và `check.sh` chỉ kiểm được Linux. Mã riêng cho Windows/macOS phải qua workflow mới coi là đã kiểm.
- Trả lời người dùng bằng tiếng Việt, ngắn gọn.
