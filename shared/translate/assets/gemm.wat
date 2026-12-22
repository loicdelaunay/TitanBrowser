;; Produit de matrices en entiers 8 bits du moteur Bergamot, avec les produits
;; scalaires du processeur (« relaxed SIMD » : AVX-VNNI, sinon AVX2). Remplace
;; `int8MultiplyAndAddBiasFallback` et `int8PrepareAFallback` du module de
;; Mozilla, dont il reprend le rangement des matrices (celui d'intgemm en
;; SSSE3), une fois et demie à deux fois plus vite. Même résultat, sauf où le
;; module sature ses sommes sur 16 bits et où VNNI ne le fait pas : comme
;; Firefox, plus juste. `ouvrier.js` l'essaie sur la machine avant de s'en
;; servir : ailleurs que sur x86, ces instructions comptent autrement.
;;
;; Le fichier gemm.wasm en est tiré :
;;   npx wat2wasm --enable-relaxed-simd gemm.wat -o gemm.wasm
;;
;; A : lignes de `width` octets non signés ; B : colonnes signées par groupes
;; de 8, entrelacées tous les 16 octets ; sortie : somme × échelle + biais.
(module
  (import "env" "memory" (memory 0))
  (func (export "multiply") (param $a i32) (param $scaleA f32) (param $zeroA f32) (param $b i32) (param $scaleB f32) (param $zeroB f32)
      (param $bias i32) (param $unquant f32) (param $rows i32) (param $width i32) (param $cols i32) (param $out i32)
    (local $factor v128) (local $col i32) (local $row i32) (local $pa i32) (local $pb i32) (local $end i32) (local $po i32) (local $x v128)
    (local $s0 v128) (local $s1 v128) (local $s2 v128) (local $s3 v128) (local $s4 v128) (local $s5 v128) (local $s6 v128) (local $s7 v128)
    (local.set $factor (f32x4.splat (f32.div (local.get $unquant) (f32.mul (local.get $scaleA) (local.get $scaleB)))))
    (loop $columns
      (local.set $row (i32.const 0))
      (local.set $pa (local.get $a))
      (local.set $po (i32.add (local.get $out) (i32.shl (local.get $col) (i32.const 2))))
      (loop $lines
        (local.set $pb (local.get $b))
        (local.set $end (i32.add (local.get $pa) (local.get $width)))
        (local.set $s0 (v128.const i32x4 0 0 0 0))
        (local.set $s1 (v128.const i32x4 0 0 0 0))
        (local.set $s2 (v128.const i32x4 0 0 0 0))
        (local.set $s3 (v128.const i32x4 0 0 0 0))
        (local.set $s4 (v128.const i32x4 0 0 0 0))
        (local.set $s5 (v128.const i32x4 0 0 0 0))
        (local.set $s6 (v128.const i32x4 0 0 0 0))
        (local.set $s7 (v128.const i32x4 0 0 0 0))
        (loop $sum
          (local.set $x (v128.load (local.get $pa)))
          (local.set $s0 (i32x4.relaxed_dot_i8x16_i7x16_add_s (v128.load offset=0 (local.get $pb)) (local.get $x) (local.get $s0)))
          (local.set $s1 (i32x4.relaxed_dot_i8x16_i7x16_add_s (v128.load offset=16 (local.get $pb)) (local.get $x) (local.get $s1)))
          (local.set $s2 (i32x4.relaxed_dot_i8x16_i7x16_add_s (v128.load offset=32 (local.get $pb)) (local.get $x) (local.get $s2)))
          (local.set $s3 (i32x4.relaxed_dot_i8x16_i7x16_add_s (v128.load offset=48 (local.get $pb)) (local.get $x) (local.get $s3)))
          (local.set $s4 (i32x4.relaxed_dot_i8x16_i7x16_add_s (v128.load offset=64 (local.get $pb)) (local.get $x) (local.get $s4)))
          (local.set $s5 (i32x4.relaxed_dot_i8x16_i7x16_add_s (v128.load offset=80 (local.get $pb)) (local.get $x) (local.get $s5)))
          (local.set $s6 (i32x4.relaxed_dot_i8x16_i7x16_add_s (v128.load offset=96 (local.get $pb)) (local.get $x) (local.get $s6)))
          (local.set $s7 (i32x4.relaxed_dot_i8x16_i7x16_add_s (v128.load offset=112 (local.get $pb)) (local.get $x) (local.get $s7)))
          (local.set $pb (i32.add (local.get $pb) (i32.const 128)))
          (br_if $sum (i32.lt_u (local.tee $pa (i32.add (local.get $pa) (i32.const 16))) (local.get $end))))
        ;; Sommes des quatre voies de chaque colonne.
        (local.set $s0 (i32x4.add (i8x16.shuffle 0 1 2 3 16 17 18 19 4 5 6 7 20 21 22 23 (local.get $s0) (local.get $s1)) (i8x16.shuffle 8 9 10 11 24 25 26 27 12 13 14 15 28 29 30 31 (local.get $s0) (local.get $s1))))
        (local.set $s2 (i32x4.add (i8x16.shuffle 0 1 2 3 16 17 18 19 4 5 6 7 20 21 22 23 (local.get $s2) (local.get $s3)) (i8x16.shuffle 8 9 10 11 24 25 26 27 12 13 14 15 28 29 30 31 (local.get $s2) (local.get $s3))))
        (local.set $s4 (i32x4.add (i8x16.shuffle 0 1 2 3 16 17 18 19 4 5 6 7 20 21 22 23 (local.get $s4) (local.get $s5)) (i8x16.shuffle 8 9 10 11 24 25 26 27 12 13 14 15 28 29 30 31 (local.get $s4) (local.get $s5))))
        (local.set $s6 (i32x4.add (i8x16.shuffle 0 1 2 3 16 17 18 19 4 5 6 7 20 21 22 23 (local.get $s6) (local.get $s7)) (i8x16.shuffle 8 9 10 11 24 25 26 27 12 13 14 15 28 29 30 31 (local.get $s6) (local.get $s7))))
        (v128.store offset=0 (local.get $po) (f32x4.add
          (f32x4.mul (f32x4.convert_i32x4_s (i32x4.add (i8x16.shuffle 0 1 2 3 4 5 6 7 16 17 18 19 20 21 22 23 (local.get $s0) (local.get $s2)) (i8x16.shuffle 8 9 10 11 12 13 14 15 24 25 26 27 28 29 30 31 (local.get $s0) (local.get $s2)))) (local.get $factor))
          (v128.load offset=0 (local.get $bias))))
        (v128.store offset=16 (local.get $po) (f32x4.add
          (f32x4.mul (f32x4.convert_i32x4_s (i32x4.add (i8x16.shuffle 0 1 2 3 4 5 6 7 16 17 18 19 20 21 22 23 (local.get $s4) (local.get $s6)) (i8x16.shuffle 8 9 10 11 12 13 14 15 24 25 26 27 28 29 30 31 (local.get $s4) (local.get $s6)))) (local.get $factor))
          (v128.load offset=16 (local.get $bias))))
        (local.set $po (i32.add (local.get $po) (i32.shl (local.get $cols) (i32.const 2))))
        (br_if $lines (i32.lt_u (local.tee $row (i32.add (local.get $row) (i32.const 1))) (local.get $rows))))
      (local.set $b (i32.add (local.get $b) (i32.shl (local.get $width) (i32.const 3))))
      (local.set $bias (i32.add (local.get $bias) (i32.const 32)))
      (br_if $columns (i32.lt_u (local.tee $col (i32.add (local.get $col) (i32.const 8))) (local.get $cols)))))

  ;; Réels de A mis en octets : arrondi au plus proche, borné à ±127, décalé de 127.
  (func (export "prepare") (param $in i32) (param $scale f32) (param $zero f32) (param $rows i32) (param $cols i32) (param $out i32)
    (local $end i32) (local $f v128)
    (local.set $f (f32x4.splat (local.get $scale)))
    (local.set $end (i32.add (local.get $out) (i32.mul (local.get $rows) (local.get $cols))))
    (loop $octets
      (v128.store (local.get $out) (i8x16.add (v128.const i8x16 127 127 127 127 127 127 127 127 127 127 127 127 127 127 127 127) (i8x16.max_s
        (v128.const i8x16 -127 -127 -127 -127 -127 -127 -127 -127 -127 -127 -127 -127 -127 -127 -127 -127)
        (i8x16.narrow_i16x8_s
          (i16x8.narrow_i32x4_s (i32x4.relaxed_trunc_f32x4_s (f32x4.nearest (f32x4.mul (v128.load offset=0 (local.get $in)) (local.get $f)))) (i32x4.relaxed_trunc_f32x4_s (f32x4.nearest (f32x4.mul (v128.load offset=16 (local.get $in)) (local.get $f)))))
          (i16x8.narrow_i32x4_s (i32x4.relaxed_trunc_f32x4_s (f32x4.nearest (f32x4.mul (v128.load offset=32 (local.get $in)) (local.get $f)))) (i32x4.relaxed_trunc_f32x4_s (f32x4.nearest (f32x4.mul (v128.load offset=48 (local.get $in)) (local.get $f)))))))))
      (local.set $in (i32.add (local.get $in) (i32.const 64)))
      (br_if $octets (i32.lt_u (local.tee $out (i32.add (local.get $out) (i32.const 16))) (local.get $end)))))
)
