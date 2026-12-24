package shapes

/** A point on the page, in mm. */
data class Point(val x: Double, val y: Double = 0.0)

sealed interface Shape {
    val area: Double
}

class Circle(val center: Point, val radius: Double) : Shape {
    override val area get() = Math.PI * radius * radius
}

fun main(args: Array<String>) {
    val shapes = listOf(Circle(Point(1.0, 2.0), 3.5), Circle(Point(4.0), 1.0))
    for ((i, shape) in shapes.withIndex()) {
        if (shape.area > 10) println("${i + 1}: ${shape.area} mm²") else println("small")
    }
    val mask: Long = 0x1F
}
