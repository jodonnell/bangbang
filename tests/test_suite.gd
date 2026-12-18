extends RefCounted
class_name TestSuite
## Base of every headless test suite. tests/run_tests.gd runs each suite in SUITES; a suite
## extends this script and implements run(). Assert with _check and _check_near, always passing
## a message (and for _check_near an explicit tolerance).

## The scene tree's root, for tests that add a scene. Set by the runner before run().
var root: Window

var _passed := 0
var _failed := 0


func run() -> void:
	push_error("A suite must implement run()")


func passed_count() -> int:
	return _passed


func failed_count() -> int:
	return _failed


func _check(condition: bool, message: String) -> void:
	if condition:
		_passed += 1
	else:
		_failed += 1
		printerr("  FAIL: ", message)


func _check_near(actual: float, expected: float, tolerance: float, message: String) -> void:
	_check(
		absf(actual - expected) <= tolerance, "%s (got %s, expected %s ± %s)" % [message, actual, expected, tolerance]
	)
