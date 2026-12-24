"""app.log and postgres.log, half an hour of a web shop."""
import datetime as d
import random

random.seed(4)
start = d.datetime(2026, 12, 21, 9, 0, 0, 120000)
app, db = [], []
paths = ["/", "/cart", "/api/items", "/login", "/orders/118", "/search?q=paper"]
for i in range(140):
    t = start + d.timedelta(seconds=13 * i + random.random() * 9)
    s = t.strftime("%Y-%m-%d %H:%M:%S,") + f"{t.microsecond // 1000:03}"
    n = random.random()
    if i in (6, 41, 42, 77):
        app.append(f"{s} ERROR orders: could not reach the payment service (try {i % 3 + 1} of 3)")
        app.append("Traceback (most recent call last):")
        app.append('  File "shop/orders.py", line 88, in pay')
        app.append("TimeoutError: no answer within 5 s")
    elif n < 0.14:
        app.append(f"{s} WARNING cache: 92% full, dropping the oldest entries")
    elif n < 0.3:
        app.append(f"{s} DEBUG session: 3f9a{i:02} renewed for user {100 + i}")
    else:
        app.append(f"{s} INFO web: GET {random.choice(paths)} 200 {random.randint(3, 90)} ms")
    if i % 5 == 0:
        u = t + d.timedelta(seconds=2)
        level = "ERROR:  deadlock detected" if i == 45 else "LOG:  checkpoint complete, wrote %d buffers" % random.randint(8, 400)
        db.append(u.strftime("%Y-%m-%d %H:%M:%S.") + f"{u.microsecond // 1000:03} UTC [{2200 + i}] {level}")
open("app.log", "w").write("\n".join(app) + "\n")
open("postgres.log", "w").write("\n".join(db) + "\n")
