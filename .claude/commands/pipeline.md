---
description: Chạy một yêu cầu qua đủ 5 subagent (searcher, planner, editor, tester, reviewer)
argument-hint: <yêu cầu>
---
Yêu cầu: $ARGUMENTS

Thực hiện yêu cầu trên theo quy trình trong @AGENTS.md. Chạy tuần tự, không bỏ bước:

1. Gọi `searcher` với mục tiêu để nhận toạ độ `file:dòng`.
2. Gọi `planner` với mục tiêu và toạ độ đó để nhận kế hoạch. Kế hoạch dài trên 25 dòng thì lưu vào `.claude/tmp/plan.md`.
3. Gọi `editor` với kế hoạch và toạ độ.
4. Gọi `tester` chạy các lệnh kiểm tra trong `CLAUDE.md`. Còn lỗi thì chuyển tối đa 25 dòng log cho `editor`; sau 2 vòng sửa mà vẫn lỗi thì dừng và báo người dùng.
5. Gọi `reviewer` rà `git diff`. Reviewer yêu cầu sửa thì quay lại bước 3.

Subagent không thấy cuộc trò chuyện này, nên mỗi lần gọi phải kèm đúng 4 mục ở phần 3 của `AGENTS.md`: Thinking, Goal, Targets, Constraints. Khi xong, báo kết quả kiểm tra thật và những gì chưa kiểm tra được.

Nếu yêu cầu ở trên để trống, hãy hỏi người dùng muốn làm gì.
