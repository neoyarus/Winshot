use super::*;
use image::Rgba;

#[test]
fn doubled_yunet_tiles_match_bilinear_sampling_with_padding_and_alpha() {
    let image = RgbaImage::from_fn(9, 7, |x, y| {
        Rgba([
            (x * 23 + y * 7) as u8,
            (x * 11) as u8,
            (y * 41) as u8,
            (255 - x * 20 - y * 11) as u8,
        ])
    });
    let padded = (24, 18);
    for tile in [
        Rect::new(0, 0, 9, 7),
        Rect::new(2, 3, 7, 4),
        Rect::new(1, 1, 4, 3),
    ] {
        let mut expected = vec![0.; 3 * padded.0 * padded.1];
        sample(
            &image,
            (tile.x as f32, tile.y as f32),
            2.,
            (tile.width as usize * 2, tile.height as usize * 2),
            padded,
            [0.; 3],
            &mut expected,
        );
        assert_eq!(double_tile(&image, tile, padded), expected);
    }
}

#[test]
#[ignore = "requires RetinaFace, YuNet, YOLOX and ONNX Runtime"]
fn local_face_and_person_networks() -> Result<()> {
    let image = RgbaImage::from_pixel(305, 192, Rgba([255; 4]));
    // Bypass the optional Windows fallback here. Verify the actual tensor
    // names, shapes and preprocessing of every bundled detector.
    let found = with_models(Model::Faces, |sessions, gpu| {
        let proposals = propose(&image, sessions.small_faces.as_mut().unwrap(), gpu)?;
        find(&image, &mut sessions.main, &proposals, gpu)
    })?;
    assert!(found.is_empty());
    let synthetic = Candidate {
        cx: 88.,
        cy: 92.,
        w: 16.,
        h: 19.,
        score: 0.96,
    };
    assert!(
        with_model(Model::Faces, |s, gpu| confirm(
            &image,
            s,
            &[synthetic, synthetic],
            gpu
        ))?
        .is_empty()
    );
    assert!(people(&image)?.is_empty());
    Ok(())
}

#[test]
fn retina_priors_decode_offsets_log_dimensions_and_confidence() {
    const N: usize = (4 * 2 + 2 + 1) * 2;
    let mut offsets = vec![0.; N * 4];
    let mut scores = vec![0.; N * 2];
    let index = 13;
    offsets[index * 4..index * 4 + 4].copy_from_slice(&[5., -5., 1.5_f32.ln() / 0.2, 0.]);
    scores[index * 2 + 1] = 0.95;
    scores[1] = 0.84;
    let result = retina_output(32, 16, &offsets, &scores, 0.85).unwrap();
    assert_eq!(result.len(), 1);
    let face = result[0];
    assert_eq!(
        (face.cx, face.cy, face.w.round(), face.h),
        (36., -4., 48., 32.)
    );
    assert_eq!(face.score, 0.95);
    assert!(retina_output(40, 16, &offsets, &scores, 0.85).is_err());
    scores[N * 2 - 1] = 0.99;
    let last = retina_output(32, 16, &offsets, &scores, 0.98).unwrap()[0];
    assert_eq!((last.cx, last.cy, last.w, last.h), (16., 16., 512., 512.));
}

#[test]
fn suppresses_smaller_contained_faces_and_duplicates() {
    let face = Candidate {
        cx: 120.,
        cy: 125.,
        w: 40.,
        h: 50.,
        score: 0.9,
    };
    let candidates = vec![
        face,
        Candidate {
            cx: 123.,
            cy: 124.,
            w: 42.,
            h: 52.,
            score: 0.99,
        },
        Candidate {
            cx: 118.,
            cy: 135.,
            w: 24.,
            h: 22.,
            score: 0.88,
        },
        Candidate {
            cx: 320.,
            score: 0.86,
            ..face
        },
        Candidate {
            h: f32::NAN,
            ..face
        },
    ];
    let result = boxes(candidates, (500, 500), true);
    assert_eq!(
        result,
        [Rect::new(102, 98, 42, 52), Rect::new(300, 100, 40, 50)]
    );
}

#[test]
fn yunet_combines_class_and_object_scores() {
    let mut classes = [0.; 16];
    let mut objectness = [0.; 16];
    let mut raw = [0.; 64];
    classes[0] = 0.1;
    objectness[0] = 0.3;
    classes[9] = 0.9;
    objectness[9] = 0.9;
    raw[36..40].copy_from_slice(&[0.5, 0.5, 2_f32.ln(), 2.5_f32.ln()]);
    let result = yunet_output(16, 4, 4, &classes, &objectness, &raw).unwrap();
    assert_eq!(result.len(), 1);
    let face = result[0];
    assert_eq!(
        (face.cx, face.cy, face.w.round(), face.h.round()),
        (24., 40., 32., 40.)
    );
    assert!((face.score - 0.9).abs() < 0.001);
    assert!(yunet_output(16, 4, 4, &classes, &objectness, &raw[..45]).is_err());
}

#[test]
fn bilinear_samples_include_mean_color_outside_the_edge() {
    let image = RgbaImage::from_fn(2, 2, |x, y| {
        let b = [0, 100, 200, 40][(2 * y + x) as usize];
        Rgba([123, 117, b, 255])
    });
    let mut values = [0.; 48];
    sample(&image, (0., 0.), 2., (4, 4), (4, 4), FACE_MEAN, &mut values);
    assert_eq!(
        values[5],
        0.75 * 0.75 * -104. + 0.75 * 0.25 * -4. + 0.25 * 0.75 * 96. + 0.25 * 0.25 * -64.
    );
    assert_eq!(values[0], 0.75 * 0.75 * -104.);
    assert_eq!(values[21], 0.);
}

#[test]
fn yolo_decodes_the_person_class_rescales_and_clips() {
    let mut prediction = vec![0.; 8400 * 85];
    let i = (20 * 80 + 10) * 85;
    prediction[i..i + 6].copy_from_slice(&[0.5, 0.5, 4_f32.ln(), 6_f32.ln(), 0.9, 0.9]);
    // Duplicate in a neighbouring cell, and a non-person elsewhere.
    prediction[i + 85..i + 91].copy_from_slice(&[-0.5, 0.5, 4_f32.ln(), 6_f32.ln(), 0.7, 0.9]);
    prediction[4..7].copy_from_slice(&[0.9, 0.1, 0.95]);
    let result = person_boxes(&prediction, 0.5, (1280, 720)).unwrap();
    assert_eq!(result, [Rect::new(136, 280, 64, 96)]);
    assert!(person_boxes(&prediction[..8500], 1., (640, 640)).is_err());
    prediction.fill(0.);
    let j = 8000 * 85;
    prediction[j..j + 6].copy_from_slice(&[0., 0., 6.25_f32.ln(), 9.375_f32.ln(), 0.9, 0.9]);
    let result = person_boxes(&prediction, 2., (300, 200)).unwrap();
    let rect = result[0];
    assert_eq!((rect.x, rect.y), (0, 0));
    assert!((50..=51).contains(&rect.width) && (75..=76).contains(&rect.height));
}

#[test]
fn uncovered_faces_add_clipped_heads_and_shoulders() {
    let person = Rect::new(1245, 268, 170, 474);
    let mut people = vec![person];
    let faces = vec![Rect::new(1299, 279, 42, 52), Rect::new(878, 228, 30, 32)];
    add_faces(&mut people, faces, (1920, 1080));
    assert_eq!(people, [person, Rect::new(848, 212, 90, 112)]);
    people.clear();
    add_faces(&mut people, vec![Rect::new(4, 2, 20, 20)], (200, 50));
    assert_eq!(people, [Rect::new(0, 0, 44, 50)]);
}
