"""measurements.csv: three million rows."""
with open("measurements.csv", "w") as f:
    f.write("id,time,station,temperature,humidity\n")
    for i in range(3_000_000):
        time = f"{i // 3600 % 24:02}:{i // 60 % 60:02}:{i % 60:02}"
        f.write(f"{i},2026-01-01T{time},S{i % 40:02},{12 + i * 7 % 170 / 10:.1f},{40 + i * 3 % 55}\n")
