// One picture from the computer, whole on the screen; a tap makes it three times as large, to be
// dragged about: a desktop's screenshot is unreadable at a phone's width. It asks nothing of
// the picture's size, which neither the computer nor a data address says.
import { useState } from 'react';
import { Image, type LayoutChangeEvent, Pressable, ScrollView, StyleSheet, View } from 'react-native';
import { tr } from '../i18n';
import { Notice } from './kit';
import { useTheme } from './theme';

const LARGER = 3;

export function PictureView({ uri, name }: { uri: string; name: string }) {
  const t = useTheme();
  const [room, setRoom] = useState({ width: 0, height: 0 });
  const [large, setLarge] = useState(false);
  const [failed, setFailed] = useState(false);
  const times = large ? LARGER : 1;
  const size = { width: room.width * times, height: room.height * times };
  if (failed) return <Notice text={tr('图片打不开')} />;
  const picture = (
    <Pressable accessibilityRole="button" accessibilityLabel={large ? tr('点一下缩小') : tr('点一下放大')} onPress={() => setLarge((l) => !l)}>
      <Image source={{ uri }} accessibilityLabel={name} resizeMode="contain" onError={() => setFailed(true)} style={[size, { backgroundColor: t.well }]} />
    </Pressable>
  );
  return (
    <View
      style={s.room}
      onLayout={(e: LayoutChangeEvent) => {
        const { width, height } = e.nativeEvent.layout;
        setRoom((old) => (old.width === width && old.height === height ? old : { width, height }));
      }}
    >
      {/* Disabled scroll views can keep their pan offsets on Android and hide the fitted image. */}
      {room.width > 0 && (large ? (
        <ScrollView nestedScrollEnabled>
          <ScrollView horizontal nestedScrollEnabled>{picture}</ScrollView>
        </ScrollView>
      ) : picture)}
    </View>
  );
}

const s = StyleSheet.create({ room: { flex: 1, overflow: 'hidden' } });
