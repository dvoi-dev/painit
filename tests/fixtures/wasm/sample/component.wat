;; Deterministic sample plugin used by the plugin-host integration tests.
;;
;; The component is intentionally written by hand so the test suite can compile
;; it with the `wat` dev-dependency instead of requiring `cargo-component`.
;; It demonstrates command registration, declarative panel rendering, Markdown
;; transformation, lifecycle delivery, capability denial, panic isolation, and
;; fuel exhaustion. The `trap` and `spin` command ids drive the two fault paths.

(component
  (type $host-ty
    (instance
      (export "log"
        (func (param "level" u32) (param "message" string)))
      (export "register-command"
        (func (param "command-id" string) (param "title" string) (result u32)))
      (export "write-note"
        (func (param "path" string) (param "content" string) (result u32)))
      (export "read-note"
        (func (param "path" string) (result (option string))))
      (export "load-data"
        (func (result (option string))))
      (export "save-data"
        (func (param "json" string) (result u32)))
      (export "notice"
        (func (param "message" string)))
    )
  )
  (import "painit:plugin/host@1.0.0" (instance $host (type $host-ty)))

  ;; The environment module owns the linear memory and the canonical ABI
  ;; allocator so the host imports can be lowered before the guest is
  ;; instantiated.
  (core module $env
    (memory (export "memory") 1)
    (global $bump (mut i32) (i32.const 1024))
    (func (export "cabi_realloc")
      (param $old i32) (param $old-size i32) (param $align i32) (param $new-size i32)
      (result i32)
      (local $ptr i32)
      (local.set $ptr
        (i32.and
          (i32.add (global.get $bump) (i32.sub (local.get $align) (i32.const 1)))
          (i32.sub (i32.const 0) (local.get $align))))
      (global.set $bump (i32.add (local.get $ptr) (local.get $new-size)))
      (local.get $ptr)
    )
  )
  (core instance $env-inst (instantiate $env))
  (alias core export $env-inst "memory" (core memory $memory))
  (alias core export $env-inst "cabi_realloc" (core func $realloc))

  (alias export $host "log" (func $host-log))
  (core func $lower-log
    (canon lower (func $host-log) (memory $memory) string-encoding=utf8))
  (alias export $host "register-command" (func $host-register))
  (core func $lower-register
    (canon lower (func $host-register) (memory $memory) string-encoding=utf8))
  (alias export $host "write-note" (func $host-write))
  (core func $lower-write
    (canon lower (func $host-write) (memory $memory) string-encoding=utf8))
  (alias export $host "read-note" (func $host-read))
  (core func $lower-read
    (canon lower (func $host-read)
      (memory $memory)
      (realloc $realloc)
      string-encoding=utf8))
  (alias export $host "load-data" (func $host-load))
  (core func $lower-load
    (canon lower (func $host-load)
      (memory $memory)
      (realloc $realloc)
      string-encoding=utf8))
  (alias export $host "save-data" (func $host-save))
  (core func $lower-save
    (canon lower (func $host-save) (memory $memory) string-encoding=utf8))
  (alias export $host "notice" (func $host-notice))
  (core func $lower-notice
    (canon lower (func $host-notice) (memory $memory) string-encoding=utf8))
  (core instance $host-core
    (export "log" (func $lower-log))
    (export "register-command" (func $lower-register))
    (export "write-note" (func $lower-write))
    (export "read-note" (func $lower-read))
    (export "load-data" (func $lower-load))
    (export "save-data" (func $lower-save))
    (export "notice" (func $lower-notice))
  )

  (core module $guest
    (import "env" "memory" (memory 1))
    (import "env" "cabi_realloc"
      (func $realloc (param i32 i32 i32 i32) (result i32)))
    (import "painit:plugin/host@1.0.0" "log"
      (func $log (param i32 i32 i32)))
    (import "painit:plugin/host@1.0.0" "register-command"
      (func $register (param i32 i32 i32 i32) (result i32)))
    (import "painit:plugin/host@1.0.0" "write-note"
      (func $write-note (param i32 i32 i32 i32) (result i32)))
    (import "painit:plugin/host@1.0.0" "read-note"
      (func $read-note (param i32 i32 i32)))
    (import "painit:plugin/host@1.0.0" "load-data"
      (func $load-data (param i32)))
    (import "painit:plugin/host@1.0.0" "save-data"
      (func $save-data (param i32 i32) (result i32)))
    (import "painit:plugin/host@1.0.0" "notice"
      (func $notice (param i32 i32)))

    (data (i32.const 0) "ready")
    (data (i32.const 8) "greet")
    (data (i32.const 16) "Greeting")
    (data (i32.const 32) "hello.md")
    (data (i32.const 48) "hi")
    (data (i32.const 64) "panel")
    (data (i32.const 72) "Sample")
    (data (i32.const 80) "Hello")
    (data (i32.const 96) "transformed")
    (data (i32.const 160) "{\"id\":\"panel\",\"title\":\"Sample\",\"root\":{\"type\":\"stack\",\"direction\":\"vertical\",\"children\":[{\"type\":\"text\",\"text\":\"Hello\",\"role\":\"body\"},{\"type\":\"button\",\"label\":\"Run\",\"action\":\"com.example.sample:greet\"}]}}")
    (data (i32.const 600) "trap")
    (data (i32.const 640) "spin")
    (data (i32.const 700) "{\"count\":1}")
    (data (i32.const 712) "data.md")
    (data (i32.const 736) "data ready")
    (data (i32.const 752) "off")
    (data (i32.const 872) "sample")
    (data (i32.const 900) "processed block")
    (data (i32.const 920) "echo.md")

    (func (export "init") (result i32)
      (call $log (i32.const 1) (i32.const 0) (i32.const 5))
      (drop
        (call $register
          (i32.const 8) (i32.const 5)
          (i32.const 16) (i32.const 8)))
      (call $write-note
        (i32.const 32) (i32.const 8)
        (i32.const 48) (i32.const 2))
      (call $read-note
        (i32.const 32) (i32.const 8)
        (i32.const 760))
      (if (i32.ne (i32.load8_u (i32.const 760)) (i32.const 0))
        (then
          (drop
            (call $write-note
              (i32.const 920) (i32.const 7)
              (i32.load (i32.const 764)) (i32.load (i32.const 768))))))
      (drop (call $save-data (i32.const 700) (i32.const 11)))
      (drop (call $load-data (i32.const 720)))
      (if (i32.ne (i32.load8_u (i32.const 720)) (i32.const 0))
        (then
          (drop
            (call $write-note
              (i32.const 712) (i32.const 7)
              (i32.load (i32.const 724)) (i32.load (i32.const 728))))))
      (call $notice (i32.const 736) (i32.const 10))
      (i32.const 0)
    )

    ;; Compares `len` bytes at `ptr` with the same bytes at `data`.
    (func $eq (param $ptr i32) (param $data i32) (param $len i32) (result i32)
      (local $index i32)
      (block $same
        (loop $next
          (br_if $same (i32.ge_u (local.get $index) (local.get $len)))
          (if
            (i32.ne
              (i32.load8_u (i32.add (local.get $ptr) (local.get $index)))
              (i32.load8_u (i32.add (local.get $data) (local.get $index))))
            (then (return (i32.const 0))))
          (local.set $index (i32.add (local.get $index) (i32.const 1)))
          (br $next)))
      (i32.const 1)
    )

    ;; Command ids are scoped as `com.example.sample:<name>`. The `<name>`
    ;; suffix selects the deterministic fault used by the host self-tests.
    (func (export "run-command") (param $ptr i32) (param $len i32) (result i32)
      (if (i32.eq (local.get $len) (i32.const 23))
        (then
          (if (call $eq (i32.add (local.get $ptr) (i32.const 19)) (i32.const 600) (i32.const 4))
            (then unreachable))
          (if (call $eq (i32.add (local.get $ptr) (i32.const 19)) (i32.const 640) (i32.const 4))
            (then (loop $spin (br $spin))))))
      (i32.const 0)
    )

    (func (export "check")
      (param $ptr i32)
      (param $len i32)
      (param $active-disc i32)
      (param $active-ptr i32)
      (param $active-len i32)
      (result i32)
      (if (i32.eq (local.get $len) (i32.const 22))
        (then
          (if (call $eq (i32.add (local.get $ptr) (i32.const 19)) (i32.const 752) (i32.const 3))
            (then (return (i32.const 0))))))
      (i32.const 1)
    )

    (func (export "render-panel") (result i32)
      (i32.store (i32.const 560) (i32.const 160))
      (i32.store (i32.const 564) (i32.const 204))
      (i32.const 560)
    )

    (func (export "transform-markdown") (param i32 i32) (result i32)
      (i32.store (i32.const 544) (i32.const 96))
      (i32.store (i32.const 548) (i32.const 11))
      (i32.const 544)
    )

    (func (export "code-blocks") (result i32)
      (i32.store (i32.const 880) (i32.const 872))
      (i32.store (i32.const 884) (i32.const 6))
      (i32.store (i32.const 560) (i32.const 880))
      (i32.store (i32.const 564) (i32.const 1))
      (i32.const 560)
    )

    (func (export "process") (param i32 i32 i32 i32 i32 i32) (result i32)
      (i32.store8 (i32.const 920) (i32.const 0))
      (i32.store (i32.const 924) (i32.const 900))
      (i32.store (i32.const 928) (i32.const 15))
      (i32.const 920)
    )

    (func (export "on-lifecycle") (param i32 i32) (result i32)
      (i32.const 0)
    )

    (func (export "dispatch-ui-event") (param i32 i32) (result i32)
      (i32.const 0)
    )

  )

  (core instance $guest-inst
    (instantiate $guest
      (with "env" (instance $env-inst))
      (with "painit:plugin/host@1.0.0" (instance $host-core))
    )
  )

  (alias core export $guest-inst "init" (core func $init-core))
  (type $init-ty (func (result u32)))
  (func $init (type $init-ty) (canon lift (core func $init-core)))
  (export "init" (func $init))

  (alias core export $guest-inst "run-command" (core func $run-core))
  (type $run-ty (func (param "command-id" string) (result u32)))
  (func $run (type $run-ty)
    (canon lift (core func $run-core)
      (memory $memory)
      (realloc $realloc)
      string-encoding=utf8))
  (export "run-command" (func $run))

  (alias core export $guest-inst "check" (core func $check-core))
  (type $check-ty
    (func (param "command-id" string) (param "active-path" (option string)) (result bool)))
  (func $check (type $check-ty)
    (canon lift (core func $check-core)
      (memory $memory)
      (realloc $realloc)
      string-encoding=utf8))
  (export "check" (func $check))

  (alias core export $guest-inst "render-panel" (core func $render-core))
  (type $render-ty (func (result string)))
  (func $render (type $render-ty)
    (canon lift (core func $render-core)
      (memory $memory)
      string-encoding=utf8))
  (export "render-panel" (func $render))

  (alias core export $guest-inst "dispatch-ui-event" (core func $ui-event-core))
  (type $ui-event-ty (func (param "event" string) (result u32)))
  (func $ui-event (type $ui-event-ty)
    (canon lift (core func $ui-event-core)
      (memory $memory)
      (realloc $realloc)
      string-encoding=utf8))
  (export "dispatch-ui-event" (func $ui-event))

  (alias core export $guest-inst "transform-markdown" (core func $transform-core))
  (type $transform-ty (func (param "source" string) (result string)))
  (func $transform (type $transform-ty)
    (canon lift (core func $transform-core)
      (memory $memory)
      (realloc $realloc)
      string-encoding=utf8))
  (export "transform-markdown" (func $transform))

  (alias core export $guest-inst "code-blocks" (core func $code-blocks-core))
  (type $code-blocks-ty (func (result (list string))))
  (func $code-blocks (type $code-blocks-ty)
    (canon lift (core func $code-blocks-core)
      (memory $memory)
      (realloc $realloc)
      string-encoding=utf8))
  (export "code-blocks" (func $code-blocks))

  (alias core export $guest-inst "process" (core func $process-core))
  (type $process-ty
    (func (param "language" string) (param "source" string) (param "source-path" string)
      (result (result string (error string)))))
  (func $process (type $process-ty)
    (canon lift (core func $process-core)
      (memory $memory)
      (realloc $realloc)
      string-encoding=utf8))
  (export "process" (func $process))

  (alias core export $guest-inst "on-lifecycle" (core func $lifecycle-core))
  (type $lifecycle-ty (func (param "event" string) (result u32)))
  (func $lifecycle (type $lifecycle-ty)
    (canon lift (core func $lifecycle-core)
      (memory $memory)
      (realloc $realloc)
      string-encoding=utf8))
  (export "on-lifecycle" (func $lifecycle))
)
