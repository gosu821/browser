# AGENTS.md — Subagent & Thinking Orchestration Rules

## 1. Ma trận Phân luồng & Mức Thinking (Effort Gate)
Chỉ sử dụng 3 mức suy nghĩ `low`, `medium`, `high` tương ứng với độ khó công việc. **Cấm dùng mức `max` (hoặc từ khoá `ultrathink`)** ở cả Agent chính lẫn mọi Subagent.

- **Tier 1 — Nhẹ / Dễ (`Thinking: low`):**
  - *Phạm vi:* 1–2 files, sửa typo, đổi tên biến, chỉnh UI/config đơn giản, fix bug đã rõ dòng lỗi.
  - *Luồng:* Agent chính xử lý trực tiếp ở mức `low` hoặc gọi `@editor` (`low`) -> `@tester` (`low`).
- **Tier 2 — Vừa / Tiêu chuẩn (`Thinking: medium`):**
  - *Phạm vi:* 3–5 files, thêm API/component chuẩn, xử lý CRUD, refactor cục bộ, viết unit test.
  - *Luồng:* `@searcher` (`low`) -> `@editor` (`medium`) -> `@tester` (`low`).
- **Tier 3 — Nặng / Khó (`Thinking: high`, hoặc lệnh `/pipeline`):**
  - *Phạm vi:* >5 files, thiết kế kiến trúc đa tầng, bất đồng bộ/race condition, tối ưu thuật toán/DB, di trú schema, bảo mật.
  - *Luồng:* `@searcher` (`low`) -> `@planner` (`high`) -> `@editor` (`medium` hoặc `high` cho logic lõi) -> `@tester` (`low`) -> `@reviewer` (`high` cho bảo mật/kiến trúc, `medium` cho thay đổi thường).

## 2. Quy trình 5 bước chuẩn (Tier 3 / `/pipeline`)
1. `@searcher` (`haiku`, `effort: low`): Quét nhanh repo, trả toạ độ `file:line_start-line_end` và chữ ký hàm.
2. `@planner` (`opus`, `effort: high`, read-only): Đọc theo toạ độ từ `@searcher` (ưu tiên `offset`/`limit`), xuất kế hoạch dưới 25 dòng và gắn nhãn độ khó (`low`/`medium`/`high`) cho từng bước sửa code. Không vượt lên `max`.
3. `@editor` (`sonnet`, `effort: medium` mặc định): Sửa code bám sát kế hoạch. Hạ xuống `low` cho bước sửa cơ học; nâng lên `high` cho bước có thuật toán/concurrency phức tạp.
4. `@tester` (`haiku`, `effort: low`): Chạy test/lint/build dừng sớm. Nếu lỗi, trích tối đa 25 dòng log lỗi cho `@editor`. **Circuit Breaker:** Tối đa 2 vòng sửa lại; nếu vẫn lỗi, dừng và báo cáo người dùng.
5. `@reviewer` (`sonnet`, `effort: medium`/`high`, read-only): Chạy `git diff` kiểm tra hồi quy, edge-case và bảo mật.

## 3. Quy tắc chống rò rỉ Token (Context & Thinking Hygiene)
- **Strict Payload:** Khi gọi subagent, CHỈ truyền 4 mục ngắn gọn:
  1. `Thinking`: `low` | `medium` | `high` (không dùng `max`)
  2. `Goal`: 1–2 câu mục tiêu cụ thể
  3. `Targets`: danh sách `file:line`
  4. `Constraints`: ràng buộc hoặc trích đoạn kế hoạch cần thiết
  *(Cấm copy lịch sử chat của người dùng hoặc chèn từ khoá `ultrathink` vào prompt).*
- **File Handoff (Task lớn):** Nếu kế hoạch dài trên 25 dòng, lưu vào `.claude/tmp/plan.md` và chỉ truyền đường dẫn file cho `@editor` và `@reviewer`.
- Phản hồi kết quả cuối cùng cho người dùng bằng tiếng Việt ngắn gọn, rõ ràng.
