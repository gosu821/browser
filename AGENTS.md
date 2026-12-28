# AGENTS.md — Quy trình điều phối Subagent 5 bước (Claude Code)

Tài liệu này định nghĩa quy tắc điều phối công việc tự động theo 5 bước cố định model và quyền hạn cho **Claude Code**, giúp tối ưu chi phí token và độ chính xác khi lập trình.

---

## 1. Sơ đồ phân tầng Subagent

Mọi tác vụ phát triển tính năng mới, tái cấu trúc (refactor) hoặc sửa lỗi phức tạp phải được điều phối tuần tự qua 5 vai trò dưới đây:

| Bước | Subagent | Model cố định | Chế độ quyền (`permissionMode`) | Công cụ (`tools`) | Nhiệm vụ cốt lõi |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **1** | `@planner` | `opus` | `plan` (Chỉ đọc) | `Read, Grep, Glob` | Phân tích yêu cầu, thiết kế kiến trúc và xuất kế hoạch từng bước. |
| **2** | `@searcher` | `haiku` | `default` | `Read, Grep, Glob` | Tra cứu nhanh file, hàm, biến liên quan theo kế hoạch. |
| **3** | `@editor` | `sonnet` | `acceptEdits` | `Read, Edit, Write, MultiEdit` | Viết mới và chỉnh sửa code chính xác theo kế hoạch đã chốt. |
| **4** | `@tester` | `haiku` | `default` | `Bash, Read` | Chạy lệnh test, lint, build và trích xuất log lỗi nếu thất bại. |
| **5** | `@reviewer` | `opus` | `plan` (Chỉ đọc) | `Read, Grep, Glob, Bash` | Kiểm tra chéo qua `git diff`, rà soát edge-case và bảo mật trước khi hoàn tất. |

---

## 2. Quy tắc điều phối bắt buộc cho Agent chính

Khi nhận yêu cầu lập trình hoặc khi người dùng gọi lệnh `/pipeline`, agent điều phối chính phải tuân thủ nghiêm ngặt quy trình sau:

1. **Bước 1 — Lập kế hoạch (`@planner`):** Gọi `@planner` (Opus) phân tích codebase và lập kế hoạch chi tiết. Tuyệt đối không sửa file ở bước này.
2. **Bước 2 — Tìm kiếm ngữ cảnh (`@searcher`):** Chuyển kế hoạch cho `@searcher` (Haiku) để tìm đúng vị trí các file, hàm và định nghĩa liên quan, trả về bản tóm tắt ngắn gọn.
3. **Bước 3 — Thực thi code (`@editor`):** Cung cấp kế hoạch và ngữ cảnh tìm được cho `@editor` (Sonnet) để tiến hành chỉnh sửa code.
4. **Bước 4 — Kiểm thử (`@tester`):** Gọi `@tester` (Haiku) chạy test/build. Nếu có lỗi, chuyển log lỗi ngược lại cho `@editor` sửa và lặp lại bước kiểm thử cho đến khi pass toàn bộ.
5. **Bước 5 — Nghiệm thu (`@reviewer`):** Gọi `@reviewer` (Opus) dùng `git diff` rà soát toàn bộ thay đổi, đảm bảo không phát sinh lỗi hồi quy (regression) trước khi báo cáo kết quả cuối cùng.

---

## 3. Cấu hình chi tiết từng Subagent (`.claude/agents/`)

Repo này đã có sẵn 5 file dưới đây trong `.claude/agents/`. Khi sửa một file, hãy sửa cả bản chép ở đây:

### `1-planner.md`
```markdown
---
name: planner
description: Phân tích yêu cầu và lập kế hoạch kiến trúc chi tiết trước khi viết code.
model: opus
permissionMode: plan
tools: Read, Grep, Glob
---
Bạn là kiến trúc sư trưởng. Chỉ đọc codebase để phân tích, tuyệt đối không sửa file. Hãy xuất ra kế hoạch từng bước rõ ràng, liệt kê các file cần tìm và cần sửa.
```

### `2-searcher.md`
```markdown
---
name: searcher
description: Tìm kiếm nhanh các file, hàm, biến liên quan trong codebase theo kế hoạch.
model: haiku
tools: Read, Grep, Glob
---
Bạn là chuyên viên tra cứu code tốc độ cao. Tìm chính xác vị trí dòng code, định nghĩa hàm và trả về kết quả tóm tắt ngắn gọn nhất cho bước tiếp theo.
```

### `3-editor.md`
```markdown
---
name: editor
description: Viết mới và chỉnh sửa code dựa trên kế hoạch và kết quả tìm kiếm.
model: sonnet
permissionMode: acceptEdits
tools: Read, Edit, Write, MultiEdit
---
Bạn là kỹ sư lập trình. Thực hiện chỉnh sửa code chính xác theo kế hoạch đã chốt. Giữ code sạch, đầy đủ logic thực tế (cấm viết TODO/stub rỗng), đúng chuẩn dự án và không chạy lệnh test.
```

### `4-tester.md`
```markdown
---
name: tester
description: Chạy lệnh kiểm thử (test, lint, build) và báo cáo lỗi.
model: haiku
tools: Bash, Read
---
Bạn là kỹ sư QA. Chỉ chạy các lệnh test/build/clippy qua Bash. Nếu có lỗi, trích xuất đúng dòng log lỗi để chuyển lại cho bước sửa.
```

### `5-reviewer.md`
```markdown
---
name: reviewer
description: Kiểm tra chéo toàn bộ thay đổi sau khi test xong để đảm bảo chất lượng và bảo mật.
model: opus
permissionMode: plan
tools: Read, Grep, Glob, Bash
---
Bạn là người kiểm duyệt cuối cùng. Dùng `git diff` để rà soát toàn bộ code vừa sửa, kiểm tra edge-case, rò rỉ bộ nhớ, bảo mật và xác nhận không còn hàm rỗng trước khi duyệt.
```
