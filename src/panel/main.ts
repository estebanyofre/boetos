import { installClientLog } from '../shared/client-log';
import { mount } from 'svelte';
import Panel from './Panel.svelte';
import { motionStyle } from '../shared/motion';
import './panel.css';

document.documentElement.style.cssText += motionStyle;
installClientLog();
mount(Panel, { target: document.getElementById('app')! });
