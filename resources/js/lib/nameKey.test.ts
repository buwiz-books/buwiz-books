import { expect, it } from 'vitest';
import { nameKey } from './nameKey';

/** The names of `the_key_of_a_name` in `src/actions/kinds.rs`. */
it.each([
    ['  Jen Santos\t', 'jen santos'],
    ['JOS\u00C9', 'jos\u00E9'],
    ['Jose\u0301', 'jos\u00E9'],
    ['G\u200BCash\uFEFF', 'gcash'],
    ['Box  at \u00A0 Home', 'box at home'],
    ['Box\u00A0at\u202FHome', 'box at home'],
    ['a\u2018b\u2019c\u201Ad\u201Be\u2032f', "a'b'c'd'e'f"],
    ['a\u201Cb\u201Dc\u201Ed\u2033e', 'a"b"c"d"e'],
    ['a\u2010b\u2011c\u2012d\u2013e\u2014f\u2015g\u2212h', 'a-b-c-d-e-f-g-h'],
    ['\u0430na', '\u0430na'],
    ['\uFF41na', '\uFF41na'],
    ['\uFB01sh', '\uFB01sh'],
])('the key of %j', (name, key) => expect(nameKey(name)).toBe(key));
