from dataclasses import dataclass


@dataclass
class Item:
    name: str
    price: float
    count: int


def total(items):
    result = 0.0
    for item in items:
        result += item.price * item.count
    return result


print("counting the stock")
items = [Item("Notebook", 4.5, 3), Item("Pencil", 1.2, 12), Item("Ruler", 2.8, 5)]
print(f"The stock is worth {total(items):.2f}")
