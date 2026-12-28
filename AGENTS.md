# AGENTS.md — Subagent Orchestration Rules

## 1. Phân luồng theo độ phức tạp (Routing Gate)
Đánh giá quy mô tác vụ trước khi gọi subagent để tránh lãng phí token khởi tạo:
- **Tier 1 (1-2 files, lỗi rõ vị trí, sửa nhỏ):** Xử lý trực tiếp hoặc chỉ gọi `@editor` -> `@tester`.
- **Tier 2 (3-5 files, tính năng vừa):** `@searcher` -> `@editor` -> `@tester`.
- **Tier 3 (>5 files, kiến trúc phức tạp, bảo mật, hoặc lệnh `/pipeline`):** Chạy đủ 5 bước: `@searcher` -> `@planner` -> `@editor` -> `@tester` -> `@reviewer`.

## 2. Quy trình 5 bước chuẩn (Tier 3 / `/pipeline`)
1. `@searcher` (haiku): Quét nhanh repo, trả về toạ độ `file:line_start-line_end` và chữ ký hàm liên quan.
2. `@planner` (opus, read-only): Chỉ đọc các toạ độ từ `@searcher` (ưu tiên `offset`/`limit`), xuất kế hoạch thực thi dưới 25 dòng. Không sửa file.
3. `@editor` (sonnet): Sửa code bám sát kế hoạch và toạ độ đã chốt.
4. `@tester` (haiku): Chạy test/lint/build. Nếu lỗi, chuyển tối đa 25 dòng log lỗi cho `@editor`. **Circuit Breaker:** Tối đa 2 vòng sửa lại; nếu vẫn lỗi, dừng ngay và báo cáo người dùng.
5. `@reviewer` (sonnet/opus, read-only): Chạy `git diff` kiểm tra hồi quy, edge-case và bảo mật.

## 3. Quy tắc chống rò rỉ Token (Context Hygiene)
- **Strict Payload:** Khi gọi subagent, CHỈ truyền 3 mục: `Goal` (1-2 câu), `Targets` (danh sách `file:line`), `Constraints` (hoặc trích đoạn kế hoạch cần thiết). Cấm copy lịch sử chat của người dùng vào prompt subagent.
- **File Handoff (Task lớn):** Nếu kế hoạch dài trên 25 dòng, Agent chính lưu vào `.claude/tmp/plan.md` và chỉ truyền đường dẫn file này cho `@editor` và `@reviewer`.
- Luôn phản hồi kết quả cuối cùng cho người dùng bằng tiếng Việt ngắn gọn, rõ ràng.
