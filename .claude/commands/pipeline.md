---
description: Chạy một yêu cầu qua đủ 5 subagent (searcher, planner, editor, tester, reviewer)
argument-hint: <yêu cầu>
---
Yêu cầu: $ARGUMENTS

Thực hiện yêu cầu trên theo quy trình trong @AGENTS.md. Chạy tuần tự, không bỏ bước:

1. `searcher`: mục tiêu → toạ độ.
2. `planner`: mục tiêu và toạ độ → kế hoạch.
3. `editor`: kế hoạch và toạ độ → sửa.
4. `tester`: kiểm tra; lỗi thì đưa kết quả cho `editor`.
5. `reviewer`: rà diff; cần sửa thì quay lại bước 3.

Prompt cho subagent và giới hạn số vòng theo phần 2 của `AGENTS.md`. Khi xong, báo kết quả kiểm tra thật và những gì chưa kiểm tra được.

Nếu yêu cầu ở trên để trống, hãy hỏi người dùng muốn làm gì.
