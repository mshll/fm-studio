use super::*;

fn host(channels: &[&[f32]]) -> Planar {
    let mut block = Planar::new(channels.len(), channels[0].len());
    for (c, samples) in channels.iter().enumerate() {
        block.channel_mut(c).copy_from_slice(samples);
    }
    block
}

#[test]
fn a_mono_plugin_hears_the_average_of_a_stereo_host() {
    let block = host(&[&[1.0, 0.0], &[0.0, 1.0]]);
    let mut plugin = vec![vec![9.0; 2]];

    feed(&block, 0, 2, &mut plugin);

    assert_eq!(plugin, vec![vec![0.5, 0.5]]);
}

#[test]
fn a_stereo_plugin_hears_a_mono_host_on_both_inputs() {
    let block = host(&[&[0.25, -0.5]]);
    let mut plugin = vec![vec![0.0; 2], vec![0.0; 2]];

    feed(&block, 0, 2, &mut plugin);

    assert_eq!(plugin, vec![vec![0.25, -0.5], vec![0.25, -0.5]]);
}

#[test]
fn a_mono_plugin_output_fills_both_host_channels() {
    let mut block = host(&[&[0.0, 0.0, 0.0], &[0.0, 0.0, 0.0]]);

    drain(&[vec![0.75, 0.5]], 2, &mut block, 1);

    assert_eq!(block.channel(0), &[0.0, 0.75, 0.5]);
    assert_eq!(block.channel(1), &[0.0, 0.75, 0.5]);
}

#[test]
fn a_stereo_plugin_output_is_averaged_into_a_mono_host() {
    let mut block = host(&[&[0.0, 0.0]]);

    drain(&[vec![1.0, 0.0], vec![0.0, 1.0]], 2, &mut block, 0);

    assert_eq!(block.channel(0), &[0.5, 0.5]);
}

#[test]
fn matching_widths_copy_straight_through() {
    let block = host(&[&[0.1, 0.2], &[0.3, 0.4]]);
    let mut plugin = vec![vec![0.0; 2], vec![0.0; 2]];
    let mut out = host(&[&[0.0, 0.0], &[0.0, 0.0]]);

    feed(&block, 0, 2, &mut plugin);
    drain(&plugin, 2, &mut out, 0);

    assert_eq!(out.channel(0), block.channel(0));
    assert_eq!(out.channel(1), block.channel(1));
}
