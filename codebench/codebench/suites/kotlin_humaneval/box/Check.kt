import kotlin.system.exitProcess

// Prints a mark for each check, with what was wanted and got.
private var name: String? = null
private var bad = false
private var failed = false

private fun line(value: Any?) = value.toString().replace("\n", "\\n")

private fun close() {
    if (name != null && !bad) println("[pass] $name")
}

fun check(call: String) {
    close()
    name = line(call)
    bad = false
}

fun wrong(want: Any?, got: Any?) {
    bad = true
    failed = true
    println("[fail] $name\n  want: ${line(want)}\n  got: ${line(got)}")
}

fun main() {
    try {
        tests()
        close()
    } catch (e: Throwable) {
        failed = true
        println("[fail] $name\n  crashed: ${line(e)}")
        e.stackTrace.firstOrNull { it.fileName == "Solution.kt" }?.let { println("  at line ${it.lineNumber}") }
    }
    exitProcess(if (failed) 1 else 0)
}
