mod tests {
    use hd_wasm::testing::module::STATIC_BASE;
    use hd_wasm::testing::static_data::*;

    use wasm_encoder::{DataSection, Encode};

    fn encoded(section: &DataSection) -> Vec<u8> {
        let mut bytes = Vec::new();
        section.encode(&mut bytes);
        bytes
    }

    #[test]
    fn constants_do_not_read_mutable_slots_padding_or_allocation_boundaries() {
        use hd_wasm::testing::module::{DataAddr, DataId, Module};
        let mut m = Module::default();
        let data: Vec<u8> = (0..8).collect();
        let at = m.static_bytes(&data, 4);
        let slot = m.static_slot(8, 4);
        let next = m.static_bytes(&[9; 8], 4);
        let read = m.static_read(at + 2, 3).expect("inside one symbol");
        assert_eq!(read.bytes, &data[2..5]);
        assert!(read.pointers.is_empty());
        for (at, len) in [(at + 6, 3), (at + 8, 1), (slot, 1), (next + 7, 2)] {
            assert!(m.static_read(at, len).is_none());
        }
        let absolute = DataAddr::absolute(STATIC_BASE);
        assert!(m.static_read(absolute, 1).is_none());
        let missing = DataAddr {
            data: DataId(99),
            offset: 0,
        };
        assert!(m.static_read(missing, 1).is_none());
    }

    /// A read through a record finds its address words by their offsets
    /// from the address read, so a copy stores the address, not the word
    /// a layout would write.
    #[test]
    fn a_read_of_a_record_names_its_address_words() {
        use hd_wasm::testing::module::Module;
        let mut m = Module::default();
        let text = m.static_bytes(b"text", 1);
        let record = m.static_record(&[0, 0, 0, 0, 4, 0, 0, 0], 4, &[(0, text)]);
        let read = m.static_read(record, 8).expect("the record");
        assert_eq!(read.pointers, vec![(0, text)]);
        let read = m.static_read(record + 4, 4).expect("its length word");
        assert!(read.pointers.is_empty());
    }

    #[test]
    fn keeps_live_interiors_and_both_sides_of_payload_boundaries() {
        let mut chunks = vec![
            Chunk {
                range: 0..16,
                live: false,
            },
            Chunk {
                range: 16..32,
                live: false,
            },
            Chunk {
                range: 32..64,
                live: false,
            },
        ];
        mark(&mut chunks, STATIC_BASE + 16);
        assert!(chunks[0].live && chunks[1].live && !chunks[2].live);
        mark(&mut chunks, STATIC_BASE + 40);
        assert!(chunks[2].live);
        mark(&mut chunks, STATIC_BASE - 1);
    }

    #[test]
    fn never_grows_and_keeps_live_data_at_its_original_offset() {
        let mut bytes = vec![b'x'; 128];
        bytes[64..].fill(b'y');
        let chunks = [
            Chunk {
                range: 0..64,
                live: false,
            },
            Chunk {
                range: 64..128,
                live: true,
            },
        ];
        let section = section(&bytes, &chunks, &mut || {}, hd_base::WasmTarget::Wasm32);
        let mut expected = DataSection::new();
        active(&mut expected, &bytes, 64..128, hd_base::WasmTarget::Wasm32);
        assert_eq!(encoded(&section), encoded(&expected));
        for width in 0..64 {
            let bytes = vec![1; width + 2];
            let chunks = [Chunk {
                range: 1..width + 1,
                live: false,
            }];
            let candidate = section_for(&bytes, &chunks);
            let mut old = DataSection::new();
            active(
                &mut old,
                &bytes,
                0..bytes.len(),
                hd_base::WasmTarget::Wasm32,
            );
            assert!(encoded(&candidate).len() <= encoded(&old).len());
        }
    }

    fn section_for(bytes: &[u8], chunks: &[Chunk]) -> DataSection {
        section(bytes, chunks, &mut || {}, hd_base::WasmTarget::Wasm32)
    }

    #[test]
    fn adjacent_small_dead_chunks_merge_and_work_is_linear() {
        for width in [100, 1000] {
            let bytes = vec![1; width * 8];
            let chunks: Vec<_> = (0..width)
                .map(|i| Chunk {
                    range: i * 8..(i + 1) * 8,
                    live: false,
                })
                .collect();
            let mut visits = 0;
            let section = section(
                &bytes,
                &chunks,
                &mut || visits += 1,
                hd_base::WasmTarget::Wasm32,
            );
            assert_eq!(visits, width);
            assert!(section.is_empty());
        }
    }
}
