---
description: Chạy một yêu cầu qua đủ 5 subagent (planner, searcher, editor, tester, reviewer)
argument-hint: <yêu cầu>
---
Yêu cầu: $ARGUMENTS

Thực hiện yêu cầu trên theo quy trình trong @AGENTS.md. Chạy tuần tự, không bỏ bước:

1. Gọi `planner` với nguyên văn yêu cầu để nhận kế hoạch.
2. Gọi `searcher` với kế hoạch đó để nhận vị trí file, hàm liên quan.
3. Gọi `editor` với kế hoạch và ngữ cảnh vừa tìm được.
4. Gọi `tester` chạy các lệnh kiểm tra trong `CLAUDE.md`. Còn lỗi thì chuyển nguyên log cho `editor` sửa rồi chạy lại `tester`, tới khi đạt hết.
5. Gọi `reviewer` rà `git diff`. Reviewer yêu cầu sửa thì quay lại bước 3.

Subagent không thấy cuộc trò chuyện này, nên mỗi lần gọi phải kèm đủ yêu cầu, kế hoạch và đường dẫn. Khi xong, báo kết quả kiểm tra thật và những gì chưa kiểm tra được.

Nếu yêu cầu ở trên để trống, hãy hỏi người dùng muốn làm gì.
