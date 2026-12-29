from pathlib import Path
import sys
s=(Path(sys.argv[1])/'src/policies/cache_aware.rs').read_text()
def extract(fn):
    i=s.index('    fn '+fn+'(')
    return s[i:s.index('\n    }', i)+6]+'\n'
src=Path('src/main.rs')
code=src.read_text()
code=code[:code.index('use std::collections::VecDeque;')]
code+=extract('cache_fixture')
code+=extract('first_move_with_similar_histories').replace('assert!(rounds.iter()', 'println!("Scale-out {rounds:?}"); assert!(rounds.iter()')
code+=extract('losing_longest_match_respects_minimum').replace('assert_eq!(picks, [0, 32, 0]);','println!("Availability {picks:?}"); assert_eq!(picks, [0, 32, 0]);')
code+='fn main(){first_move_with_similar_histories(); losing_longest_match_respects_minimum();}\n'
src.write_text(code)
