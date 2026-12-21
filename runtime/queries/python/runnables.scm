;; What the code lenses of Python files run (see `runnables` in languages.toml).

;; if __name__ == "__main__":
((if_statement
  condition: (comparison_operator
    (identifier) @_name
    (string (string_content) @_main))) @run.main
  (#eq? @_name "__name__")
  (#eq? @_main "__main__"))

;; pytest's tests: test functions, also methods of test classes.
((function_definition
  name: (identifier) @name) @run.test
  (#match? @name "^test"))
