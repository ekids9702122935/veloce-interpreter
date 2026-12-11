import React, { useEffect, useState } from 'react';
import { DashboardApp } from './dashboard/DashboardApp';
import { OverlayApp } from './overlay/OverlayApp';
import { useAppStore } from './store/useAppStore';

export const App: React.FC = () => {
  const init = useAppStore((s) => s.init);
  const [route, setRoute] = useState(() => window.location.hash || '#/overlay');

  useEffect(() => {
    void init();
    const onHash = () => setRoute(window.location.hash || '#/overlay');
    window.addEventListener('hashchange', onHash);
    return () => window.removeEventListener('hashchange', onHash);
  }, [init]);

  if (route.includes('dashboard')) {
    return <DashboardApp />;
  }
  return <OverlayApp />;
};
