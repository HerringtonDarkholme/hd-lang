mod tests {
    use hd_host::internals::limits::is_heap_exhausted;

    #[test]
    fn heap_failure_classification_preserves_typed_errors_through_context() {
        let out_of_memory = hd_engine::Error::from(hd_engine::OutOfMemory::new(100))
            .context("initial heap allocation");
        assert!(is_heap_exhausted(&out_of_memory));
        let os_out_of_memory =
            hd_engine::Error::from(std::io::Error::from(std::io::ErrorKind::OutOfMemory))
                .context("initial OS allocation");
        assert!(is_heap_exhausted(&os_out_of_memory));
        assert!(is_heap_exhausted(
            &hd_engine::Trap::AllocationTooLarge.into()
        ));
        assert!(!is_heap_exhausted(
            &hd_engine::Trap::UnreachableCodeReached.into()
        ));
        assert!(!is_heap_exhausted(&hd_engine::Error::msg(
            "unrelated engine error"
        )));
    }

    #[cfg(unix)]
    #[test]
    fn initial_unix_mmap_oom_is_a_heap_failure_without_string_matching() {
        let error = hd_engine::Error::from(rustix::io::Errno::NOMEM)
            .context("initial linear backing allocation");
        assert!(is_heap_exhausted(&error));
        let permission_denied =
            hd_engine::Error::from(rustix::io::Errno::PERM).context("a different OS failure");
        assert!(!is_heap_exhausted(&permission_denied));
    }
}
